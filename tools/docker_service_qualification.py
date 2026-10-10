"""Qualify a committed source snapshot with the cached Linux toolchain in Docker."""
from __future__ import annotations
import argparse,hashlib,json,os,re,shutil,signal,stat,subprocess,tarfile,tempfile,time,uuid
from pathlib import Path
from datetime import datetime,timezone
from qualify_service_workflows import sha,save

CONTAINER_WORKSPACE = Path('/workspace')
CONTAINER_QUALIFICATION = Path('/qualification')

def command(args,timeout=30):
    result=subprocess.run([str(x)for x in args],capture_output=True,text=True,timeout=timeout)
    if result.returncode:raise RuntimeError('command failed: '+str(args)+'\n'+result.stderr[-2000:])
    return result.stdout

def string_operations():
    """Rava.String's operations: those of the matrix the signature table checks."""
    from check_stdlib import operation_matrix
    return len({row['operation'] for row in operation_matrix(Path(__file__).resolve().parent.parent)})


def validate_driver_report(driver, report, source_commit, directory=None):
    """Validate the exported driver's own scope without borrowing legacy counts."""
    if report.get('status') != 'passed' or report.get('source_commit') != source_commit:
        raise ValueError('Linux gate source or completion identity differs')
    result = {'status': 'passed', 'gate_counts': report['gate_counts'],
              'workflow_counts': report['workflow_counts']}
    if driver == 'tools/qualify_stdlib.py':
        if (report.get('milestone') != 'E02' or report.get('target') != 'aarch64-unknown-linux-gnu'
                or report.get('artifacts', {}).get('rava', {}).get('magic') != '7f454c46'
                or report.get('stage_counts', {}).get('stdlib', {}).get('operations') != string_operations()
                or report.get('stage_counts', {}).get('stdlib', {}).get('engines') != ['reference', 'native']
                or report.get('source_files_before') != report.get('source_files_after')
                or not report.get('source_files_after')):
            raise ValueError('E02 Linux gate evidence is incomplete')
        from qualify_stdlib import validate_e02
        if directory is None:
            raise ValueError('E02 Linux gate requires retained report bytes')
        evidence = directory / 'e02.json'
        if evidence.is_symlink() or sha(evidence) != report.get('records', {}).get('e02.json'):
            raise ValueError('E02 Linux gate retained report identity differs')
        e02 = json.loads(evidence.read_text())
        counts = validate_e02(Path(__file__).resolve().parent.parent, e02, report['artifacts'], report['stdlib_identity'], require_processes=True)
        if any(row['target'] != report['target'] for row in e02['tests'] + e02['documentation_tests']):
            raise ValueError('E02 Linux receipt target differs')
        if report.get('stage_counts', {}).get('e02') != counts:
            raise ValueError('E02 Linux gate counts differ from executable results')
        from qualify_stdlib import process_log_inventory
        logs = process_log_inventory(directory, [(f'e02-processes/{index:04d}', row)
                                                for index, row in enumerate(e02['processes'])])
        if logs != report.get('e02_process_logs'):
            raise ValueError('E02 Linux retained process inventory differs')
        expected_paths = {process['path'] + '/' + name for process in logs['processes'] for name in process['files']}
        retained = directory / 'e02-processes'
        expected_paths.update(process['path'] for process in logs['processes'])
        if ({str(path.relative_to(directory)) for path in retained.rglob('*')} != expected_paths
                or any(path.is_symlink() for path in retained.rglob('*'))
                or any(report['records'].get(process['path'] + '/' + name) != file['sha256']
                       for process in logs['processes'] for name, file in process['files'].items())):
            raise ValueError('E02 Linux retained process files differ')
        result.update(milestone='E02', stage_counts=report['stage_counts'],
                      stdlib_identity=report['stdlib_identity'])
    elif report.get('standalone', {}).get('magic') != '7f454c46':
        raise ValueError('expected a Linux ELF executable')
    return result


def container_script(driver, timeout, with_release=False, release_timeout=2400):
    if with_release and driver != 'tools/qualify_stdlib.py':
        raise ValueError('extracted release requires the ecosystem qualification driver')
    script = f'''set -eu
cd /workspace
tar -xf /snapshot/source.tar
mkdir -p target
ln -s /qualification target/qualification
python3 -B {driver} --workspace /workspace --source-manifest /snapshot/source.json --report-dir /out/gate --timeout {timeout}
'''
    if with_release:
        script += f'''python3 -B - <<'PY'
import sys
from pathlib import Path
sys.path.insert(0, 'tools')
from docker_service_qualification import run_container_release
raise SystemExit(run_container_release(Path('/workspace'), Path('/snapshot/source.json'), Path('/out/gate'), Path('/out/release'), {release_timeout}))
PY
'''
    return script


def retire_container_debug(root, gate_directory, gate, output):
    """Retire only the owned container's debug build after exported evidence checks."""
    from qualify_stdlib import ARTIFACTS, REPORTS
    debug = root / 'target/debug'
    record = {'status': 'pending', 'path': str(debug), 'source_commit': gate.get('source_commit'),
              'started_at': datetime.now(timezone.utc).isoformat()}
    try:
        if (root != CONTAINER_WORKSPACE or root.is_symlink() or root.resolve() != root
                or (root / '.git').exists() or gate_directory.resolve().is_relative_to(root)
                or output.resolve().is_relative_to(root)
                or not shutil.rmtree.avoids_symlink_attacks):
            raise ValueError('debug retirement requires the isolated container workspace and exported evidence')
        if gate.get('status') != 'passed' or json.loads((gate_directory / 'run.json').read_text()) != gate:
            raise ValueError('debug retirement requires the retained passing gate')
        records, artifacts = gate.get('records', {}), gate.get('artifacts', {})
        if set(artifacts) != {*ARTIFACTS, 'zed_rava.wasm'}:
            raise ValueError('retained gate artifact inventory differs')
        required = {'verify.log', 'source.json', 'payload-identity.json', *REPORTS.values()}
        for name, artifact in artifacts.items():
            if artifact.get('path') != 'pair/' + name:
                raise ValueError('retained gate artifact path differs')
            required.add(artifact['path'])
        if not required <= set(records):
            raise ValueError('retained gate evidence is incomplete')
        for name, digest in records.items():
            path = gate_directory / name
            if (Path(name).is_absolute() or '\\' in name or any(p in ('', '.', '..') for p in name.split('/'))
                    or path.is_symlink() or not path.resolve().is_relative_to(gate_directory.resolve())
                    or not path.is_file() or sha(path) != digest):
                raise ValueError('retained gate evidence hash differs: ' + name)
        for artifact in artifacts.values():
            path = gate_directory / artifact['path']
            if records[artifact['path']] != artifact['sha256'] or path.stat().st_size != artifact['bytes']:
                raise ValueError('retained gate artifact identity differs')
        record['evidence_files_verified'] = len(records)
        record['gate_report_sha256'] = sha(gate_directory / 'run.json')
        root_fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            target_fd = os.open('target', os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=root_fd)
            try:
                if not stat.S_ISDIR(os.stat('debug', dir_fd=target_fd, follow_symlinks=False).st_mode):
                    raise ValueError('owned debug path must be an ordinary directory')
                count, logical, allocated, seen = 0, 0, 0, set()
                for _folder, directories, names, directory_fd in os.fwalk('debug', dir_fd=target_fd, follow_symlinks=False):
                    metadata = [os.fstat(directory_fd)]
                    metadata.extend(os.stat(name, dir_fd=directory_fd, follow_symlinks=False) for name in names)
                    metadata.extend(item for name in directories
                                    if stat.S_ISLNK((item := os.stat(name, dir_fd=directory_fd, follow_symlinks=False)).st_mode))
                    for item in metadata:
                        count += 1
                        key = (item.st_dev, item.st_ino)
                        if key not in seen:
                            seen.add(key)
                            logical += item.st_size
                            allocated += item.st_blocks * 512
                record.update(status='verified', entries=count, logical_bytes=logical, allocated_bytes=allocated)
                save(output, record)
                shutil.rmtree('debug', dir_fd=target_fd)
                if (sha(gate_directory / 'run.json') != record['gate_report_sha256']
                        or any(sha(gate_directory / name) != digest for name, digest in records.items())):
                    raise ValueError('retained gate evidence changed during debug retirement')
                record['evidence_files_verified_after'] = len(records)
                record['status'] = 'removed'
            finally:
                os.close(target_fd)
        finally:
            os.close(root_fd)
    except Exception as error:
        record.update(status='failed', error=str(error))
        raise
    finally:
        record['finished_at'] = datetime.now(timezone.utc).isoformat()
        save(output, record)
    return record


def run_container_release(root, manifest_path, gate_directory, release_directory, timeout):
    """Run the dist implementation after a passing gate on the same owned source."""
    from m06_campaign import ProcessScope, execute_process
    from qualify_stdlib import build_lock, check_source
    import sys
    record = {'status': 'running', 'started_at': datetime.now(timezone.utc).isoformat(),
              'gate_report_sha256': sha(gate_directory / 'run.json')}
    output = release_directory.parent / 'release-qualification.json'
    log = release_directory.parent / 'release.log'
    scope, handlers, source = ProcessScope(), {}, None
    try:
        source = json.loads(manifest_path.read_text())
        gate = json.loads((gate_directory / 'run.json').read_text())
        validate_driver_report('tools/qualify_stdlib.py', gate, source['commit'], gate_directory)
        if release_directory.exists():
            raise ValueError('choose an absent extracted release directory')
        if release_directory.parent.resolve().is_relative_to(root.resolve()):
            raise ValueError('container release output must be outside the source workspace')
        volume = os.environ.get('RAVA_QUALIFICATION_VOLUME', '')
        if not re.fullmatch(r'rava-qualification-[0-9a-f]{32}', volume):
            raise ValueError('owned qualification volume identity is missing')
        record.update(source_commit=source['commit'], source_files_before=check_source(root, source),
                      source_manifest_sha256=sha(manifest_path))
        optimization = re.search(r'pub const NATIVE_OPTIMIZATION: &str = "(-O[02])";',
                                 (root / 'crates/rava-codegen/src/lib.rs').read_text())
        pin = re.search(r'^channel\s*=\s*"([^"]+)"', (root / 'rust-toolchain.toml').read_text(), re.M)
        if optimization is None or pin is None:
            raise ValueError('release optimization or Rust toolchain pin is missing')
        environment = {key: value for key, value in os.environ.items() if not key.startswith('RAVA_')}
        if 'RAVA_CLANG' in os.environ:
            environment['RAVA_CLANG'] = os.environ['RAVA_CLANG']
        environment.update(CARGO_NET_OFFLINE='true', CARGO_BUILD_JOBS='1', CARGO_INCREMENTAL='0',
                           CARGO_TARGET_DIR=str(root / 'target'), RUSTUP_TOOLCHAIN=pin[1],
                           RUST_TEST_THREADS='1', PYTHONDONTWRITEBYTECODE='1')
        record['command'] = [sys.executable, '-B', 'tools/release.py', '--workspace', str(root),
                             '--source-manifest', str(manifest_path), '--output', str(release_directory),
                             '--native-optimization=' + optimization[1]]
        for number in (signal.SIGINT, signal.SIGTERM):
            handlers[number] = signal.signal(number, lambda _number, _frame: scope.cancel())
        save(output, record)
        with build_lock(root / 'target'):
            record['debug_cleanup'] = retire_container_debug(
                root, gate_directory, gate, release_directory.parent / 'debug-cleanup.json')
            # Nested release commands own separate sessions. Keep outer scratch
            # for the container lifetime: Docker stops every session before the
            # existing owner removes this qualification volume.
            temporary = tempfile.mkdtemp(prefix='rt-', dir=CONTAINER_QUALIFICATION)
            environment['TMPDIR'] = temporary
            record['temporary_directory'] = {'path': temporary, 'cleanup_scope': 'qualification_volume',
                                               'volume': volume, 'lifetime': 'container'}
            record['environment'] = {name: environment[name] for name in (
                'TMPDIR', 'CARGO_NET_OFFLINE', 'CARGO_BUILD_JOBS', 'CARGO_INCREMENTAL',
                'CARGO_TARGET_DIR', 'RUSTUP_TOOLCHAIN', 'RUST_TEST_THREADS')}
            save(output, record)
            code, interrupted = execute_process(record['command'], log, root, environment, timeout, scope)
        record.update(exit_code=code, interrupted=interrupted)
        if code or interrupted:
            raise ValueError('extracted release failed or was interrupted; inspect release.log')
        record['release'] = validate_release_report(release_directory, source, gate)
        record['status'] = 'passed'
    except (Exception, KeyboardInterrupt) as error:
        record.update(status='failed', error=str(error) or type(error).__name__)
    finally:
        for number, handler in handlers.items():
            signal.signal(number, handler)
        if source is not None:
            try:
                record['source_files_after'] = check_source(root, source)
                if sha(manifest_path) != record.get('source_manifest_sha256'):
                    raise ValueError('source manifest changed during extracted release')
            except Exception as error:
                record.update(status='failed', source_error=str(error))
        record['finished_at'] = datetime.now(timezone.utc).isoformat()
        if log.is_file(): record['log_sha256'] = sha(log)
        cleanup = release_directory.parent / 'debug-cleanup.json'
        if cleanup.is_file():
            record['debug_cleanup'] = json.loads(cleanup.read_text())
            record['debug_cleanup_sha256'] = sha(cleanup)
        save(output, record)
    return 0 if record['status'] == 'passed' else 1


def validate_release_report(directory, manifest, gate):
    """Check exported archive bytes, shipping artifacts and extracted-install scope."""
    report = json.loads((directory / 'report.json').read_text())
    identity = json.loads((directory / 'source.json').read_text())
    manifest_digest = hashlib.sha256(json.dumps(manifest['files'], sort_keys=True).encode()).hexdigest()
    source = {'commit': manifest['commit'], 'clean': True, 'manifest_sha256': manifest_digest}
    release, installation = report.get('release', {}), report.get('installation', {})
    standard = installation.get('standard_library', {})
    editor = standard.get('editor_features', {})
    if (report.get('status') != 'passed' or report.get('target') != 'aarch64-unknown-linux-gnu'
            or report.get('source') != source or identity != {**source, 'files': manifest['files']}
            or release.get('source') != source or release.get('target') != report['target']
            or release.get('source_timestamp') != manifest['timestamp']
            or report.get('deterministic_packaging') is not True
            or installation.get('status') != 'passed'
            or type(installation.get('checks')) is not int or installation['checks'] <= 0
            or not isinstance(installation.get('commands'), list)
            or len(installation['commands']) != installation['checks']
            or installation.get('source_removed_before_native_execution') is not True
            or standard.get('operations') != gate['stage_counts']['stdlib'].get('operations')
            or standard.get('engines') != ['reference', 'native']
            or standard.get('operation_cases') != gate['stage_counts']['stdlib']['operation_cases']
            or standard.get('package_lock_schema') != 2
            or editor.get('completion_operations') != standard.get('operations')
            or any(editor.get(key) is not True for key in ('public_hover', 'public_signature', 'private_intrinsics_hidden'))
            or any(standard.get(key) is not True for key in ('mismatched_runtime_rejected',
                    'installed_sources_readonly', 'definition_navigation', 'source_removed_before_execution'))):
        raise ValueError('extracted Linux release source or qualification scope differs')
    for row in installation['commands']:
        code = row.get('exit_code')
        if (type(row.get('expected_success')) is not bool or type(code) is not int
                or (row['expected_success'] and (code != 0 or row.get('status') != 'passed'))
                or (not row['expected_success'] and (code <= 0 or row.get('status') != 'failed'
                    or row.get('error') != f'process exited {code}'))):
            raise ValueError('extracted installation command evidence differs')
        if 'expected_exit' in row and (type(row['expected_exit']) is not int
                or row['expected_exit'] not in (0, 1) or row['expected_exit'] != code
                or row['expected_success'] != (row['expected_exit'] == 0)):
            raise ValueError('extracted installation exact expected exit differs')
    for key in ('bundle_digest', 'bridge_digest'):
        if release.get('standard_library', {}).get(key) != gate['stdlib_identity'][key]:
            raise ValueError('release standard identity differs from the qualified gate')
    if standard.get('bridge_digest') != gate['stdlib_identity']['bridge_digest']:
        raise ValueError('extracted installation used a different standard bridge')
    from qualify_stdlib import validate_e02
    from check_e02 import SOURCE_PATHS
    root = Path(__file__).resolve().parent.parent
    e02 = installation.get('e02', {})
    counts = validate_e02(root, e02, release.get('artifacts', {}), gate['stdlib_identity'])
    if (counts != gate['stage_counts'].get('e02')
            or any(row['target'] != report['target'] for row in e02['tests'] + e02['documentation_tests'])):
        raise ValueError('extracted E02 scope or source removal differs')
    commands = [row for row in installation['commands'] if re.fullmatch(r'e02-[0-9]{4}', row.get('label', ''))]
    if (len(commands) != len(e02['commands']) or any(
            actual.get('label') != f'e02-{index:04d}'
            or actual.get('expected_exit') != expected['expected_exit']
            or actual.get('stdout_sha256') != expected['stdout_sha256']
            for index, (actual, expected) in enumerate(zip(commands, e02['commands'])))):
        raise ValueError('extracted E02 command records differ from their checked summary')
    removed = [row for row in installation['commands'] if row.get('label', '').startswith('e02-native-without-sources-')]
    if (len(removed) != len(e02['source_removed_native']['results']) or any(
            actual.get('label') != f'e02-native-without-sources-{index}'
            or actual.get('expected_success') is not True or actual.get('exit_code') != 0
            or actual.get('status') != 'passed' or 'error' in actual
            or actual.get('stdout_sha256') != expected['stdout_sha256']
            for index, (actual, expected) in enumerate(zip(removed, e02['source_removed_native']['results'])))):
        raise ValueError('extracted E02 source-removed command records differ')
    for actual, expected in zip(removed, e02['source_removed_native']['results']):
        command = actual.get('command')
        if (not isinstance(command, list) or not command or not all(isinstance(arg, str) for arg in command)
                or [os.fsencode(arg).hex() for arg in command[1:]] != expected['arguments_hex']):
            raise ValueError('extracted E02 source-removed argument bytes differ')
    e02_editor = installation.get('e02_editor', {})
    modules = e02_editor.get('modules', [])
    from check_e02 import OPERATIONS
    expected_modules = ['Rava.Arguments', 'Rava.Codec', 'Rava.Json']
    if (e02_editor.get('status') != 'passed' or e02_editor.get('failure_definition') is not True
            or e02_editor.get('private_intrinsics_hidden') is not True
            or not isinstance(modules, list) or [row.get('module') for row in modules] != expected_modules
            or any(type(row.get('completion_operations')) is not int
                   or row['completion_operations'] != len(OPERATIONS[row['module']])
                   or row.get('definition_navigation') is not True
                   or not isinstance(row.get('hover'), str) or not row['hover'].strip()
                   or not isinstance(row.get('signature'), dict)
                   or not isinstance(row['signature'].get('label'), str) or not row['signature']['label'].strip()
                   or not isinstance(row['signature'].get('parameters'), list)
                   for row in modules)
            or '_rava_' in json.dumps(e02_editor) or 'KernelArguments' in json.dumps(e02_editor)):
        raise ValueError('extracted E02 editor evidence is incomplete')
    from qualify_stdlib import release_e02_process_logs
    process_logs = release_e02_process_logs(directory / 'installation', installation['commands'])
    if process_logs != installation.get('e02_process_logs'):
        raise ValueError('extracted E02 process log inventory differs')
    fixture_sources = {name: (root / 'examples/complete/e02' / name).read_bytes() for name in SOURCE_PATHS}
    archive = report.get('archive', {})
    name = archive.get('path', '')
    if not name or Path(name).name != name or '\\' in name:
        raise ValueError('invalid exported release archive path')
    path = directory / name
    if path.is_symlink() or sha(path) != archive.get('sha256') or path.stat().st_size != archive.get('bytes'):
        raise ValueError('exported release archive hash or size differs')
    if path.with_suffix(path.suffix + '.sha256').read_text() != archive['sha256'] + '  ' + name + '\n':
        raise ValueError('exported release archive checksum differs')
    artifacts = release.get('artifacts', {})
    if set(artifacts) != {'rava', 'rava-lsp', 'librava_runtime.a'}:
        raise ValueError('release shipping artifact inventory differs')
    found, members, roots, total = set(), set(), set(), 0
    with tarfile.open(path, 'r:gz') as bundle:
        for member in bundle:
            relative = Path(member.name)
            total += member.size
            if (not member.isfile() or relative.is_absolute() or '..' in relative.parts
                    or '\\' in member.name or member.name in members or member.size < 0
                    or len(members) >= 10000 or total > 384 * 1024 * 1024):
                raise ValueError('invalid exported archive inventory')
            members.add(member.name)
            roots.add(relative.parts[0])
            if len(roots) != 1:
                raise ValueError('exported archive has multiple roots')
            suffix = '/'.join(relative.parts[1:])
            if suffix.startswith('bin/') and suffix[4:] in artifacts:
                artifact = suffix[4:]
                stream = bundle.extractfile(member)
                digest = hashlib.sha256()
                for block in iter(lambda: stream.read(1048576), b''): digest.update(block)
                if (artifact in found or digest.hexdigest() != artifacts[artifact].get('sha256')
                        or member.size != artifacts[artifact].get('bytes')):
                    raise ValueError('exported release shipping artifact differs: ' + artifact)
                found.add(artifact)
            elif suffix.startswith('share/rava/qualification/e02/'):
                fixture = suffix.removeprefix('share/rava/qualification/e02/')
                if fixture in fixture_sources:
                    if (suffix in found or member.size != len(fixture_sources[fixture])
                            or bundle.extractfile(member).read() != fixture_sources[fixture]):
                        raise ValueError('archived E02 qualification source differs: ' + fixture)
                    found.add(suffix)
            elif suffix == 'release.json':
                if 'release.json' in found or member.size > 4 * 1024 * 1024 or json.load(bundle.extractfile(member)) != release:
                    raise ValueError('archived release metadata differs')
                found.add('release.json')
    if found != set(artifacts) | {'release.json'} | {'share/rava/qualification/e02/' + name for name in fixture_sources}:
        raise ValueError('exported archive omits release artifacts or metadata')
    return {'status': 'passed', 'report_sha256': sha(directory / 'report.json'),
            'archive': archive, 'artifacts': artifacts, 'installation_checks': installation['checks'],
            'standard_library': standard, 'e02': counts, 'e02_editor': e02_editor, 'e02_process_logs': process_logs}


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--workspace',type=Path,default=Path.cwd());p.add_argument('--output',type=Path,required=True)
    p.add_argument('--driver',choices=['tools/qualify_service_workflows.py','tools/qualify_tasks.py','tools/qualify_m06.py','tools/qualify_m07.py','tools/qualify_diagnostics.py','tools/qualify_stdlib.py'],default='tools/qualify_service_workflows.py')
    p.add_argument('--image',default='rava-m05-linux:rust-1.96-clang19')
    p.add_argument('--registry',type=Path,default=Path.home()/'.cargo/registry')
    p.add_argument('--tree-sitter',type=Path,help='prepared Linux arm64 Tree-sitter executable')
    p.add_argument('--wasi-stdlib',type=Path,help='prepared Rust 1.96.0 wasm32-wasip2 rustlib directory')
    p.add_argument('--with-release',action='store_true',help='qualify the ecosystem extracted release after its gate in the same container')
    p.add_argument('--release-timeout',type=int,default=2400)
    p.add_argument('--tmpfs-size',default='5g');p.add_argument('--memory',default='7g');p.add_argument('--timeout',type=int,default=2400)
    a=p.parse_args();root=a.workspace.resolve();out=a.output.resolve();registry=a.registry.resolve()
    if a.with_release and a.driver != 'tools/qualify_stdlib.py':p.error('--with-release requires tools/qualify_stdlib.py')
    if a.timeout <= 0 or a.release_timeout <= 0:p.error('timeouts must be positive')
    if out.exists():raise SystemExit('choose an absent output directory')
    if command(['git','-C',root,'status','--porcelain']).strip():raise SystemExit('commit the source snapshot before qualification')
    head=command(['git','-C',root,'rev-parse','HEAD']).strip();image=json.loads(command(['docker','image','inspect',a.image]))[0]
    if image['Os']!='linux' or image['Architecture']!='arm64':raise SystemExit('expected a cached Linux arm64 toolchain')
    tree=(a.tree_sitter or root/'target/verification-tools/tree-sitter-linux-arm64').resolve()
    wasi=(a.wasi_stdlib or Path(command(['rustc','--print','sysroot']).strip())/'lib/rustlib/wasm32-wasip2').resolve()
    if not tree.is_file() or not any((wasi/'lib').glob('libstd-*.rlib')):
        raise SystemExit('prepare Linux Tree-sitter and the Rust 1.96.0 wasm32-wasip2 standard library before the offline gate')
    out.mkdir(parents=True);snapshot=out/'snapshot';snapshot.mkdir();source=snapshot/'source.tar'
    subprocess.run(['git','-C',str(root),'archive','--format=tar','-o',str(source),head],check=True,timeout=60)
    names=command(['git','-C',root,'ls-files','-z']).split('\0');names=[n for n in names if n]
    manifest={'commit':head,'timestamp':int(command(['git','-C',root,'show','-s','--format=%ct',head])),
              'files':{n:sha(root/n)for n in names}};save(snapshot/'source.json',manifest)
    name='rava-m06-services-'+head[:10]+'-'+str(os.getpid());uid=os.getuid();gid=os.getgid();results=out/'results';results.mkdir()
    state={'status':'preparing','source_commit':head,'started_at':datetime.now(timezone.utc).isoformat(),'container':name,'image':{'id':image['Id'],'tag':a.image,'os':image['Os'],'architecture':image['Architecture']},'snapshot_sha256':sha(source),'source_manifest_sha256':sha(snapshot/'source.json'),'network':'none','user':str(uid)+':'+str(gid),'tmpfs_size':a.tmpfs_size,'memory':a.memory}
    state['editor_prerequisites']={'tree_sitter_sha256':sha(tree),'wasi_files':{str(p.relative_to(wasi)):sha(p) for p in wasi.rglob('*') if p.is_file()}}
    state.update(gate_status='pending', release_status='pending' if a.with_release else 'separate')
    save(out/'container.json',state)
    script=container_script(a.driver,a.timeout,a.with_release,a.release_timeout)
    args=['docker','create','--name',name,'--pull=never','--network=none','--read-only','--cap-drop=ALL','--security-opt=no-new-privileges','--user',f'{uid}:{gid}','--memory',a.memory,'--memory-swap',a.memory,'--tmpfs',f'/workspace:rw,exec,size={a.tmpfs_size},uid={uid},gid={gid}','--tmpfs',f'/tmp:rw,exec,size=256m,uid={uid},gid={gid}','--tmpfs',f'/cargo:rw,size=64m,uid={uid},gid={gid}','-v',f'{registry}:/cargo/registry:ro','-v',f'{snapshot}:/snapshot:ro','-v',f'{results}:/out:rw','-w','/workspace','-e','RAVA_CLANG=/usr/bin/clang-19',a.image,'sh','-ec',script]
    index=args.index(a.image)
    args[index:index]=['-v',f'{tree}:/editor-tools/tree-sitter:ro','-v',f'{wasi}:/usr/local/rustup/toolchains/1.96.0-aarch64-unknown-linux-gnu/lib/rustlib/wasm32-wasip2:ro','-e','RAVA_TREE_SITTER=/editor-tools/tree-sitter','-e','XDG_CACHE_HOME=/workspace/target/editor-cache']
    # Docker Desktop's tmpfs omits POSIX ACL support. Keep qualification files
    # on an owned ext4 volume so ACL preservation is tested on a capable filesystem.
    volume='rava-qualification-'+uuid.uuid4().hex
    args[args.index(a.image):args.index(a.image)]=['-v',volume+':/qualification:rw','-e','RAVA_QUALIFICATION_VOLUME='+volume]
    state['qualification_volume']=volume
    state['runner_sha256']=sha(Path(__file__))
    state['command']=args;created=False;volume_created=False
    try:
        command(['docker','volume','create',volume]);volume_created=True
        command(['docker','run','--rm','--pull=never','--network=none','--read-only',
                 '--cap-drop=ALL','--cap-add=CHOWN','--security-opt=no-new-privileges',
                 '--user','0:0','-v',volume+':/qualification',a.image,
                 'chown',f'{uid}:{gid}','/qualification'])
        probe="import os,struct; p='/qualification/.acl-probe'; open(p,'w').close(); a=struct.pack('<I',2)+b''.join(struct.pack('<HHI',*r) for r in [(1,6,4294967295),(2,4,12345),(4,4,4294967295),(16,4,4294967295),(32,0,4294967295)]); os.setxattr(p,'system.posix_acl_access',a); assert os.getxattr(p,'system.posix_acl_access')==a; os.unlink(p)"
        command(['docker','run','--rm','--pull=never','--network=none','--read-only',
                 '--cap-drop=ALL','--security-opt=no-new-privileges','--user',f'{uid}:{gid}',
                 '-v',volume+':/qualification',a.image,'python3','-c',probe])
        state['acl_preflight']='passed'
        command(args);created=True;state['status']='running';save(out/'container.json',state)
        with (out/'container.log').open('wb')as log:
            process=subprocess.Popen(['docker','start','-a',name],stdout=log,stderr=subprocess.STDOUT)
            try:process.wait(timeout=a.timeout+(a.release_timeout if a.with_release else 0)+180)
            except (subprocess.TimeoutExpired,KeyboardInterrupt):
                command(['docker','stop','-t','10',name]);process.wait(timeout=30);state['interrupted']=True
        inspect=json.loads(command(['docker','inspect',name]))[0];save(out/'container-inspect.json',inspect)
        state['container_state']=inspect['State'];state['exit_code']=inspect['State']['ExitCode']
        result=results/'gate/run.json'
        state['gate_status']='failed'
        if not result.exists():raise RuntimeError('Linux gate report missing; inspect container and gate logs')
        report=json.loads(result.read_text())
        if report['status']!='passed':raise RuntimeError(report.get('error','Linux gate did not complete'))
        for artifact in report['artifacts'].values():
            if sha(result.parent/artifact['path'])!=artifact['sha256']:raise ValueError('exported Linux artifact hash mismatch')
        state.update(validate_driver_report(a.driver, report, head, results / 'gate'))
        state['gate_status']='passed'
        if a.with_release:
            state['release_status']='failed'
            source_record=json.loads((results/'release-qualification.json').read_text())
            temporary=source_record.get('temporary_directory',{})
            state['release_temporary_storage']=temporary
            if (source_record.get('status')!='passed' or source_record.get('source_commit')!=head
                    or source_record.get('source_files_before')!=len(manifest['files'])
                    or source_record.get('source_files_after')!=len(manifest['files'])
                    or source_record.get('source_manifest_sha256')!=sha(snapshot/'source.json')
                    or source_record.get('gate_report_sha256')!=sha(result)):
                raise ValueError('Linux extracted release source checks failed')
            temporary_path=Path(temporary.get('path',''))
            if (temporary.get('cleanup_scope')!='qualification_volume' or temporary.get('lifetime')!='container'
                    or temporary.get('volume')!=volume or temporary_path.parent!=Path('/qualification')
                    or not temporary_path.name.startswith('rt-')):
                raise ValueError('Linux release temporary storage ownership differs')
            cleanup=source_record.get('debug_cleanup',{})
            if (cleanup.get('status')!='removed' or cleanup.get('path')!='/workspace/target/debug'
                    or cleanup.get('evidence_files_verified')!=len(report['records'])
                    or cleanup.get('evidence_files_verified_after')!=len(report['records'])
                    or source_record.get('debug_cleanup_sha256')!=sha(results/'debug-cleanup.json')):
                raise ValueError('Linux debug retirement evidence differs')
            state['debug_cleanup']=cleanup
            state['release_qualification']=validate_release_report(results/'release',manifest,report)
            state['release_status']='passed'
        if state['exit_code'] or state.get('interrupted'):raise RuntimeError('Linux container failed or was interrupted')
        if 'task_counts' in report:state['task_counts']=report['task_counts']
        for key in ['campaign_counts','campaign_stages','campaign_report_sha256']:
            if key in report:state[key]=report[key]
    except Exception as exc:state.update(status='failed',error=str(exc))
    finally:
        if created:
            try:
                inspection=json.loads(command(['docker','inspect',name]))[0]
                if inspection['State']['Running']:command(['docker','stop','-t','10',name])
                command(['docker','rm',name]);state['container_removed']=True
            except Exception as exc:state['cleanup_error']=str(exc)
        if volume_created:
            try:
                command(['docker','volume','rm',volume]);state['qualification_volume_removed']=True
            except Exception as exc:state['volume_cleanup_error']=str(exc)
        state['finished_at']=datetime.now(timezone.utc).isoformat();save(out/'container.json',state)
    print(json.dumps({k:state[k]for k in ['status','source_commit','gate_counts','workflow_counts','error','cleanup_error']if k in state},indent=2),flush=True)
    return 0 if state['status']=='passed'else 1
if __name__=='__main__':raise SystemExit(main())
