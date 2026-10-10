"""Qualify one committed ecosystem source snapshot and retain measured gate evidence."""
from __future__ import annotations

import argparse
from contextlib import contextmanager
from datetime import datetime, timezone
import fcntl
import json
import os
from pathlib import Path, PurePosixPath
import platform
import re
import shutil
import signal
import stat
import struct
import subprocess
import sys
import tempfile

from check_stdlib import operation_matrix
from check_e02 import validate_report as validate_e02_report
from complete_programs import NAMES as COMPLETE_PROGRAMS
from m06_campaign import ProcessScope, execute_process
from qualify_m07 import complete_workflow_counts
from qualify_service_workflows import gate_counts, save, sha, verify_source
from verify_zed import inventory

REPORTS = {
    'editor': 'editor.json', 'stdlib': 'stdlib.json', 'e02': 'e02.json',
    'native_reference': 'native-smoke.json', 'package': 'package-smoke.json',
    'resources': 'm05-smoke.json', 'complete_programs': 'm07-complete-programs.json',
    'typed_properties': 'typed-properties.json', 'query_schedules': 'm08-query-schedules.json',
}
ARTIFACTS = ('rava', 'rava-lsp', 'rava-stdlib-payload', 'librava_runtime.a')
TARGETS = {'aarch64-apple-darwin', 'aarch64-unknown-linux-gnu'}
HEX = re.compile(r'[0-9a-f]{64}')


def text_command(command, root, env):
    result = subprocess.run(list(map(str, command)), cwd=root, env=env,
                            capture_output=True, text=True, timeout=60)
    if result.returncode:
        raise ValueError(f'command failed: {command}: {result.stderr[-2000:]}')
    return result.stdout


def check_source(root, manifest):
    root = root.resolve()
    if not re.fullmatch(r'[0-9a-f]{40}', manifest.get('commit', '')):
        raise ValueError('source manifest requires an exact commit')
    files = manifest.get('files')
    if not isinstance(files, dict) or not files:
        raise ValueError('source manifest is empty')
    for name, digest in files.items():
        relative = PurePosixPath(name)
        if (not name or '\\' in name or relative.is_absolute()
                or any(part in ('', '.', '..') for part in name.split('/'))
                or not isinstance(digest, str) or not HEX.fullmatch(digest)):
            raise ValueError('invalid source identity: ' + name)
        path = root / name
        if path.is_symlink() or not path.resolve().is_relative_to(root):
            raise ValueError('source path escapes or aliases the snapshot: ' + name)
    checked = verify_source(root, manifest)
    if (root / '.git').exists():
        if text_command(['git', 'rev-parse', 'HEAD'], root, os.environ).strip() != manifest['commit']:
            raise ValueError('source HEAD differs from manifest')
        if text_command(['git', 'status', '--porcelain'], root, os.environ).strip():
            raise ValueError('qualification requires clean committed source')
        tracked = set(text_command(['git', 'ls-files', '-z'], root, os.environ).split('\0')) - {''}
        if tracked != set(files):
            raise ValueError('source manifest does not cover the complete tracked inventory')
    else:
        actual = {str(path.relative_to(root)) for path in root.rglob('*')
                  if path.is_file() and path.relative_to(root).parts[0] != 'target'}
        if actual != set(files):
            raise ValueError('archive source inventory differs from its manifest')
    return checked


@contextmanager
def build_lock(target):
    target.mkdir(parents=True, exist_ok=True)
    with (target / '.ecosystem-qualification.lock').open('a+') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise ValueError('another qualification driver owns this build directory') from error
        try:
            yield
        finally:
            fcntl.flock(lock, fcntl.LOCK_UN)


def successful_counts(report):
    if report.get('status') != 'passed' and report.get('success') is not True:
        raise ValueError('stage did not pass')
    counts = report.get('counts')
    if (not isinstance(counts, dict) or type(counts.get('passed')) is not int
            or counts['passed'] <= 0
            or any(type(n) is not int or n < 0 for n in counts.values())
            or any(counts.get(key, 0) != 0 for key in ('failed', 'skipped', 'pending'))):
        raise ValueError('stage counts are incomplete or include failures')
    rows = report.get('results')
    if (not isinstance(rows, list) or len(rows) != counts['passed']
            or any(row.get('status') != 'passed' for row in rows)):
        raise ValueError('stage counts disagree with executable result rows')
    return counts


def e02_counts(report):
    """Derive counts only from the fully validated executable report."""
    return {'commands': len(report['commands']),
            'application_cases': len({row['name'] for row in report['application']}),
            'application_executions': len(report['application']),
            'tests': len(report['tests']),
            'expected_assertion_failures': sum(row['status'] == 'failed' for row in report['tests']),
            'documentation_tests': len(report['documentation_tests']),
            'operations': len(report['operations']),
            'operation_executions': sum(len(row['engines']) for row in report['operations']),
            'source_removed_native': report['source_removed_native']['cases'],
            'engines': report['engines']}


def validate_e02(root, report, artifacts, identity, *, require_processes=False):
    if require_processes and not isinstance(report.get('processes'), list):
        raise ValueError('E02 gate requires retained process records')
    validate_e02_report(report, compiler_sha256=artifacts['rava']['sha256'],
                        runtime_sha256=artifacts['librava_runtime.a']['sha256'],
                        bundle_digest=identity['bundle_digest'], bridge_digest=identity['bridge_digest'],
                        fixture_root=root / 'examples/complete/e02', require_source_removed=True)
    for key, name in (('compiler', 'rava'), ('runtime', 'librava_runtime.a')):
        if report['pair'][key]['bytes'] != artifacts[name]['bytes']:
            raise ValueError('E02 report artifact size differs from the retained pair')
    return e02_counts(report)


def validate_reports(root, reports, artifacts, identity):
    counts = {}
    for name in ('native_reference', 'package', 'resources', 'complete_programs',
                 'typed_properties', 'query_schedules'):
        counts[name] = successful_counts(reports[name])
    for name in ('native_reference', 'package', 'typed_properties', 'query_schedules'):
        for key, artifact in [('compiler', 'rava'), ('runtime', 'librava_runtime.a')]:
            if reports[name].get(key, {}).get('sha256') != artifacts[artifact]['sha256']:
                raise ValueError(f'{name} used a different {key}')
    complete = reports['complete_programs']
    for key, artifact in [('compiler_sha256', 'rava'), ('runtime_sha256', 'librava_runtime.a')]:
        if complete.get(key) != artifacts[artifact]['sha256']:
            raise ValueError('complete programs used a different artifact')
    programs = complete.get('programs', [])
    if (set(programs) != set(COMPLETE_PROGRAMS) or len(set(programs)) != len(programs)
            or set(programs) != {row.get('program') for row in complete['results']}
            or counts['complete_programs'].get('programs') != len(programs)):
        raise ValueError('complete-program inventory differs from its results')
    counts['workflows'] = complete_workflow_counts(complete)
    editor = reports['editor']
    sources, queries = inventory(root)
    checks = editor.get('checks', [])
    names = {row.get('check') for row in checks}
    required = {'conventional-corpus', 'maintained-corpus', 'isolated-shipping-manifest',
                'main-runnable', 'helper-not-runnable', 'embedded-formats', 'extension-format',
                'manifest-and-launcher-tests', 'wasi-extension', 'extension-artifact-location',
                *[p.stem for p in queries.glob('*.scm')]}
    if (editor.get('status') != 'passed' or not required <= names or len(names) != len(checks)
            or any(row.get('exit_code') != 0 for row in checks)
            or editor.get('source_files') != len(sources)
            or editor.get('query_families') != len(list(queries.glob('*.scm')))
            or editor.get('wasm', {}).get('sha256') != artifacts['zed_rava.wasm']['sha256']):
        raise ValueError('editor corpus, queries or WASI evidence is incomplete')
    counts['editor'] = {'checks': len(checks), 'source_files': len(sources),
                        'query_families': editor['query_families'],
                        'rust_tests': sum(int(n) for row in checks for n in re.findall(
                            r'test result: ok\. (\d+) passed', row.get('stdout', '') + row.get('stderr', '')))}
    standard = reports['stdlib']
    matrix = operation_matrix(root)
    operations = len({row['operation'] for row in matrix})
    if (standard.get('status') != 'passed' or standard.get('operations') != operations
            or standard.get('operation_cases') != len(matrix)
            or standard.get('engines') != ['reference', 'native']
            or type(standard.get('checks')) is not int or standard['checks'] <= 0):
        raise ValueError('complete both-engine String evidence is required')
    for key in ('bundle_digest', 'bridge_digest'):
        if (not isinstance(identity.get(key), str) or not HEX.fullmatch(identity[key])
                or standard.get(key) != identity[key]):
            raise ValueError('stdlib identity differs from the compiled payload tool')
    counts['stdlib'] = {key: standard[key] for key in ('checks', 'operations', 'operation_cases', 'engines')}
    counts['e02'] = validate_e02(root, reports['e02'], artifacts, identity, require_processes=True)
    return counts


PROCESS_FILES = ('stdout.log', 'stderr.log', 'process.json')


def process_log_inventory(directory, named_rows, *, complete=True):
    """Validate settled named records; preserve raw bytes and portable locations."""
    processes, seen = [], set()
    for relative, row in named_rows:
        relative = str(relative)
        parts = relative.split('/')
        if (not relative or relative in seen or any(part in ('', '.', '..') for part in parts)
                or '\\' in relative or Path(relative).is_absolute()):
            raise ValueError('invalid or duplicate E02 process log path')
        seen.add(relative)
        path = directory
        for part in parts:
            path = path / part
            if path.is_symlink() or not path.is_dir():
                raise ValueError('E02 process log directory is missing or aliases another path')
        names = {child.name for child in path.iterdir()}
        if ('process.json' not in names or not names <= set(PROCESS_FILES)
                or (complete and names != set(PROCESS_FILES))):
            raise ValueError('E02 process log inventory differs')
        files = {}
        for name in sorted(names):
            file = path / name
            info = file.lstat()
            if not stat.S_ISREG(info.st_mode):
                raise ValueError('E02 process evidence must be a regular file')
            files[name] = {'sha256': sha(file), 'bytes': info.st_size}
        expected = {key: value for key, value in row.items()
                    if key not in ('expected_exit', 'expected_success', 'label')}
        if json.loads((path / 'process.json').read_bytes()) != expected:
            raise ValueError('E02 process record differs from retained report')
        if row.get('status') not in ('passed', 'failed'):
            raise ValueError('E02 process record has not settled')
        if ('stdout_sha256' in row and files.get('stdout.log', {}).get('sha256') != row['stdout_sha256']
                or (complete and files['stderr.log']['bytes'] != 0)):
            raise ValueError('E02 process output differs from retained report')
        processes.append({'path': relative, 'files': files})
    return {'processes': processes, 'files': sum(len(row['files']) for row in processes),
            'bytes': sum(file['bytes'] for row in processes for file in row['files'].values())}


def retain_e02_process_logs(root, out, report):
    rows = report.get('processes')
    if not isinstance(rows, list):
        raise ValueError('E02 report omits named process records')
    qualification = (root / 'target/qualification').resolve(strict=True)
    destination = out / 'e02-processes'
    destination.mkdir(exist_ok=True)
    if destination.is_symlink():
        raise ValueError('E02 retained process directory aliases another path')
    expected_names = {f'{index:04d}' for index in range(len(rows))}
    if {path.name for path in destination.iterdir()} - expected_names:
        raise ValueError('E02 retained process inventory has unexpected entries')
    complete = report.get('status') == 'passed'
    for index, row in enumerate(rows):
        source = Path(row['log'])
        resolved = source.resolve(strict=True)
        if (source.is_symlink() or source.parent.is_symlink()
                or resolved.parent.parent != qualification
                or not resolved.parent.name.startswith('e02-processes-')
                or source.name != f'{index:04d}'):
            raise ValueError('E02 process logs are outside the owned qualification directory')
        before = process_log_inventory(resolved.parent, [(resolved.name, row)], complete=complete)
        target = destination / f'{index:04d}'
        target.mkdir(exist_ok=True)
        if target.is_symlink():
            raise ValueError('E02 retained process path is a symlink')
        for name in before['processes'][0]['files']:
            file = target / name
            if not file.exists():
                with (resolved / name).open('rb') as source_file, file.open('xb') as output:
                    shutil.copyfileobj(source_file, output)
        after = process_log_inventory(destination, [(target.name, row)], complete=complete)
        if before != after or process_log_inventory(resolved.parent, [(resolved.name, row)], complete=complete) != before:
            raise ValueError('E02 process evidence changed while retaining it')
    return process_log_inventory(out, [(f'e02-processes/{index:04d}', row)
                                      for index, row in enumerate(rows)], complete=complete)


def release_e02_process_logs(directory, rows):
    selected = [(row['label'], row) for row in rows if isinstance(row.get('label'), str)
                and re.fullmatch(r'e02-(?:[0-9]{4}|native-without-sources-[0-9]+|lsp)', row['label'])]
    editors = [row for relative, row in selected if relative == 'e02-lsp']
    if (len(editors) != 1 or editors[0].get('expected_success') is not True
            or editors[0].get('exit_code') != 0 or editors[0].get('status') != 'passed'
            or 'error' in editors[0]):
        raise ValueError('extracted E02 editor process did not complete successfully')
    expected = {relative for relative, _ in selected}
    actual = {path.name for path in directory.iterdir() if path.name.startswith('e02-') and path.is_dir()}
    if expected != actual:
        raise ValueError('extracted E02 process directories differ from named records')
    return process_log_inventory(directory, selected)


def preserve_prior_reports(root, out):
    prior = out / 'prior-reports'
    for name in REPORTS.values():
        path = root / 'target/qualification' / name
        if path.exists() or path.is_symlink():
            if path.is_symlink() or not path.is_file():
                raise ValueError('invalid previous gate report: ' + str(path))
            prior.mkdir(exist_ok=True)
            shutil.move(str(path), prior / name)


def retain_artifacts(target, out):
    pair = out / 'pair'
    pair.mkdir()
    result = {}
    sources = {name: target / 'debug' / name for name in ARTIFACTS}
    sources['zed_rava.wasm'] = target / 'wasm32-wasip2/release/zed_rava.wasm'
    for name, source in sources.items():
        expected = sha(source)
        destination = pair / name
        shutil.copy2(source, destination)
        if sha(source) != expected or sha(destination) != expected:
            raise ValueError('artifact changed during retention: ' + name)
        with destination.open('rb') as stream:
            magic = stream.read(4).hex()
        result[name] = {'path': str(destination.relative_to(out)), 'sha256': expected,
                        'bytes': destination.stat().st_size, 'magic': magic}
    return result


def probe_linux_temporary_filesystem(temporary):
    descriptor, path = tempfile.mkstemp(prefix='.filesystem-', dir=temporary)
    try:
        device = os.fstat(descriptor).st_dev
        acl = struct.pack('<I', 2) + b''.join(struct.pack('<HHI', *row) for row in (
            (1, 6, 0xffffffff), (2, 4, 12345), (4, 4, 0xffffffff),
            (16, 4, 0xffffffff), (32, 0, 0xffffffff)))
        for name, value in (('user.rava.review', b'preserved metadata'),
                            ('system.posix_acl_access', acl)):
            os.setxattr(descriptor, name, value)
            if os.getxattr(descriptor, name) != value:
                raise ValueError('temporary filesystem did not preserve ' + name)
        return {'path': path, 'device': device, 'user_xattr': 'passed', 'posix_acl': 'passed'}
    finally:
        os.close(descriptor)
        os.unlink(path)


def qualification(root, manifest_path, out, target, timeout, full=False):
    if out.exists():
        raise ValueError('choose an absent qualification report directory')
    out.mkdir(parents=True)
    record = {'milestone': 'E02', 'status': 'running', 'started_at': datetime.now(timezone.utc).isoformat(),
              'platform': platform.platform(), 'machine': platform.machine(),
              # Design 107: stages whose exact inputs passed before are reused, not rerun.
              'command': [sys.executable, '-B', 'tools/gate.py', '--summary', str(out / 'gate-stages.json'),
                          *(['--full'] if full else [])],
              'release_qualification': {'status': 'separate', 'scope': 'extracted installation and archive identity'}}
    scope = ProcessScope()
    handlers = {}
    source = None
    gate_started = False
    env = {key: value for key, value in os.environ.items() if not key.startswith('RAVA_')}
    for key in ('RAVA_CLANG', 'RAVA_TREE_SITTER', 'RAVA_GATE_STORE'):
        if key in os.environ:
            env[key] = os.environ[key]
    env.update(CARGO_NET_OFFLINE='true', CARGO_BUILD_JOBS='6', CARGO_INCREMENTAL='0',
               RUST_TEST_THREADS='6', PYTHON=sys.executable, PYTHONDONTWRITEBYTECODE='1',
               CARGO_TARGET_DIR=str(target))
    env.setdefault('CARGO_PROFILE_DEV_DEBUG', '0')
    env.setdefault('CARGO_PROFILE_TEST_DEBUG', '0')
    env.setdefault('CARGO_PROFILE_TEST_STRIP', 'symbols')
    try:
        source_bytes = manifest_path.read_bytes()
        source = json.loads(source_bytes)
        record.update(source_commit=source.get('commit'), source_manifest_sha256=sha(manifest_path))
        (out / 'source.json').write_bytes(source_bytes)
        record['source_files_before'] = check_source(root, source)
        pin = re.search(r'^channel\s*=\s*"([^"]+)"', (root / 'rust-toolchain.toml').read_text(), re.M)
        if pin is None:
            raise ValueError('Rust toolchain pin is missing')
        env['RUSTUP_TOOLCHAIN'] = pin[1]
        installed = text_command(['rustup', 'toolchain', 'list'], root, env).splitlines()
        if not any(line.split()[0].startswith(pin[1] + '-') for line in installed):
            raise ValueError('pinned Rust toolchain must be installed before offline qualification')
        toolchain = text_command(['rustc', '-Vv'], root, env)
        host = re.search(r'^host: (.+)$', toolchain, re.M)
        release = re.search(r'^release: (.+)$', toolchain, re.M)
        if host is None or host[1] not in TARGETS or release is None or release[1] != pin[1]:
            raise ValueError('toolchain version or host target is outside the ecosystem qualification profile')
        record.update(target=host[1], toolchain=toolchain,
                      cargo=text_command(['cargo', '-V'], root, env),
                      clang=text_command([env.get('RAVA_CLANG', 'clang'), '--version'], root, env),
                      python=platform.python_version())
        for number in (signal.SIGINT, signal.SIGTERM):
            handlers[number] = signal.signal(number, lambda _number, _frame: scope.cancel())
        with build_lock(target):
            temporary_root = root / 'target/qualification'
            temporary_root.mkdir(parents=True, exist_ok=True)
            env['TMPDIR'] = tempfile.mkdtemp(prefix='ecosystem-', dir=temporary_root)
            record['environment'] = {key: value for key, value in env.items() if key.startswith(('CARGO_', 'RUST_', 'RUSTUP_')) or key in ('PYTHON', 'TMPDIR', 'RAVA_CLANG', 'RAVA_TREE_SITTER', 'RAVA_GATE_STORE')}
            if host[1] == 'aarch64-unknown-linux-gnu':
                record['temporary_filesystem'] = probe_linux_temporary_filesystem(env['TMPDIR'])
            preserve_prior_reports(root, out)
            save(out / 'run.json', record)
            gate_started = True
            code, interrupted = execute_process(record['command'], out / 'verify.log', root, env, timeout, scope)
            record.update(exit_code=code, interrupted=interrupted)
            if (out / 'gate-stages.json').is_file():
                record['stages'] = json.loads((out / 'gate-stages.json').read_bytes())
            if interrupted or code != 0:
                raise ValueError('repository gate interrupted or failed; inspect verify.log')
            reports = {}
            for stage, name in REPORTS.items():
                original = root / 'target/qualification' / name
                if not original.is_file() or original.is_symlink():
                    raise ValueError('gate did not produce ' + name)
                data = original.read_bytes()
                reports[stage] = json.loads(data)
                (out / name).write_bytes(data)
            record['artifacts'] = retain_artifacts(target, out)
            identity_command = [str(target / 'debug/rava-stdlib-payload'), '--json']
            code, interrupted = execute_process(identity_command, out / 'payload-identity.log', root, env, 60, scope)
            if interrupted or code:
                raise ValueError('compiled payload identity request failed')
            identity = json.loads((out / 'payload-identity.log').read_text())
            save(out / 'payload-identity.json', identity)
            counts = validate_reports(root, reports, record['artifacts'], identity)
            record['stage_counts'] = counts
            record['workflow_counts'] = counts['workflows']
            record['gate_counts'] = gate_counts((out / 'verify.log').read_text(errors='replace'), {
                'native_reference_smoke': counts['native_reference']['passed'],
                'package_smoke': counts['package']['passed'],
                'M05_resource_smoke': counts['resources']['passed'],
            })
            record['stdlib_identity'] = identity
            if manifest_path.read_bytes() != source_bytes:
                raise ValueError('source manifest changed during qualification')
            record['source_files_after'] = check_source(root, source)
            record['status'] = 'passed'
    except (Exception, KeyboardInterrupt) as error:
        record.update(status='failed', error=str(error) or type(error).__name__)
    finally:
        for number, handler in handlers.items():
            signal.signal(number, handler)
        if source is not None:
            try:
                record['source_files_final'] = check_source(root, source)
            except Exception as error:
                record.update(status='failed', source_error=str(error))
        if gate_started:
            for name in REPORTS.values():
                original = root / 'target/qualification' / name
                if original.is_file() and not original.is_symlink() and not (out / name).exists():
                    shutil.copy2(original, out / name)
        if gate_started and (out / 'e02.json').is_file():
            try:
                record['e02_process_logs'] = retain_e02_process_logs(root, out, json.loads((out / 'e02.json').read_bytes()))
            except Exception as error:
                record.update(status='failed', e02_process_log_error=str(error))
        record['finished_at'] = datetime.now(timezone.utc).isoformat()
        record['records'] = {str(path.relative_to(out)): sha(path)
                             for path in out.rglob('*') if path.is_file()
                             and path != out / 'run.json' and 'temporary' not in path.relative_to(out).parts}
        save(out / 'run.json', record)
    print(json.dumps({key: record[key] for key in ('status', 'source_commit', 'target', 'gate_counts', 'stage_counts', 'error', 'source_error') if key in record}, indent=2), flush=True)
    return 0 if record['status'] == 'passed' else 1


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--workspace', type=Path, default=Path.cwd())
    parser.add_argument('--source-manifest', type=Path, required=True)
    parser.add_argument('--report-dir', type=Path, required=True)
    parser.add_argument('--target-dir', type=Path)
    parser.add_argument('--timeout', type=int, default=2400)
    parser.add_argument('--full', action='store_true', help='rerun every gate stage, ignoring stored results')
    args = parser.parse_args(argv)
    if args.timeout <= 0:
        parser.error('timeout must be positive')
    root = args.workspace.resolve()
    target = args.target_dir or Path(os.environ.get('CARGO_TARGET_DIR', root / 'target'))
    if not target.is_absolute():
        target = root / target
    return qualification(root, args.source_manifest.resolve(), args.report_dir.resolve(), target.resolve(),
                         args.timeout, args.full)


if __name__ == '__main__':
    raise SystemExit(main())
