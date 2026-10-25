"""Build a local release candidate and qualify its extracted installation."""
from __future__ import annotations
import argparse
from datetime import datetime, timezone
import gzip
import io
import json
import os
from pathlib import Path, PurePosixPath
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from benchmark import CORPUS, ProcessFailure, clean_env, digest, run_process, save, sha, source_identity, text_command
from configuration_catalog import base_release
from check_stdlib import SMOKE as STANDARD_SMOKE, load_operation_matrix, verify_operations
from check_e02 import COMMAND_LOG_LIMIT as E02_LOG_LIMIT, OPERATIONS as E02_OPERATIONS, verify as verify_e02
sys.path.insert(0, str(Path(__file__).resolve().parent / 'native_host'))
import sdk_inventory  # noqa: E402

TARGETS = {'aarch64-apple-darwin', 'aarch64-unknown-linux-gnu'}
# The installed payload is about 331 MB in 10,750 files once it carries the
# adapter SDK closure (214 MB, 10,371 files; Design 111); these bounds leave
# room for twice that before extraction refuses an archive.
EXPANSION_LIMIT = 768 * 1024 * 1024
MAX_MEMBERS = 20_000


def release_environment():
    """Retain explicit build resource and toolchain choices in the offline build."""
    environment = clean_env()
    if 'CARGO_BUILD_JOBS' in os.environ:
        jobs = os.environ['CARGO_BUILD_JOBS']
        if not jobs or any(c not in '0123456789' for c in jobs) or int(jobs) <= 0:
            raise ValueError('CARGO_BUILD_JOBS must be a positive integer')
        environment['CARGO_BUILD_JOBS'] = jobs
    if 'RUSTUP_TOOLCHAIN' in os.environ:
        environment['RUSTUP_TOOLCHAIN'] = os.environ['RUSTUP_TOOLCHAIN']
    return environment


# Release builds carry no host path: the workspace, the build directory, the
# Cargo registry and the Rust toolchain appear under these neutral prefixes.
NEUTRAL_PREFIXES = {'workspace': '/rava/src', 'target': '/rava/target', 'registry': '/cargo/registry',
                    'toolchain': '/rust/toolchain'}


def remap_paths(environment, workspace, target_directory, cargo_home, sysroot):
    """Map host paths to NEUTRAL_PREFIXES in Rust and C compilation alike."""
    pairs = [(Path(workspace), NEUTRAL_PREFIXES['workspace']),
             (Path(target_directory), NEUTRAL_PREFIXES['target']),
             (Path(cargo_home) / 'registry', NEUTRAL_PREFIXES['registry']),
             (Path(sysroot), NEUTRAL_PREFIXES['toolchain'])]
    for path, _ in pairs:
        if '=' in str(path) or any(c.isspace() for c in str(path)):
            raise ValueError(f'cannot remap a path containing "=" or white space: {path}')
    environment = dict(environment)
    environment['CARGO_ENCODED_RUSTFLAGS'] = '\x1f'.join(
        f'--remap-path-prefix={path}={prefix}' for path, prefix in pairs)
    flags = ' '.join(f'-ffile-prefix-map={path}={prefix}' for path, prefix in pairs)
    environment['CFLAGS'] = environment['CXXFLAGS'] = flags
    return environment


def release_version(metadata):
    """The workspace's shipping crates must agree on their Cargo version."""
    names = {'rava-cli', 'rava-lsp', 'rava-runtime', 'rava-stdlib'}
    packages = [p for p in metadata['packages'] if p['name'] in names and p.get('source') is None]
    versions = {p['version'] for p in packages}
    if {p['name'] for p in packages} != names or len(versions) != 1:
        raise ValueError('shipping crate versions disagree or are missing')
    return versions.pop()


def archive(stage, destination, epoch):
    with destination.open('xb') as output, gzip.GzipFile(filename='', mode='wb', fileobj=output, mtime=epoch) as compressed:
        with tarfile.open(fileobj=compressed, mode='w') as bundle:
            for path in sorted(stage.rglob('*')):
                if path.is_symlink(): raise ValueError('staging symlink rejected')
                if not path.is_file(): continue
                info = tarfile.TarInfo(stage.name + '/' + path.relative_to(stage).as_posix())
                info.size = path.stat().st_size
                info.mtime = epoch
                info.mode = 0o755 if os.access(path, os.X_OK) else 0o644
                with path.open('rb') as data: bundle.addfile(info, data)


def extract(bundle, destination):
    destination.mkdir(parents=True, exist_ok=False)
    total, seen, roots = 0, set(), set()
    with tarfile.open(bundle, 'r:gz') as source:
        for info in source:
            path = PurePosixPath(info.name)
            if (not info.isfile() or info.size < 0 or path.is_absolute() or '..' in path.parts
                    or not path.parts or '\\' in info.name or info.name in seen):
                raise ValueError('unsafe or duplicate archive member')
            roots.add(path.parts[0]); seen.add(info.name); total += info.size
            if total > EXPANSION_LIMIT or len(seen) > MAX_MEMBERS or len(roots) > 1:
                raise ValueError('archive expansion limit or root invalid')
            target = destination.joinpath(*path.parts)
            target.parent.mkdir(parents=True, exist_ok=True)
            data = source.extractfile(info)
            with target.open('xb') as output: shutil.copyfileobj(data, output)
            target.chmod(0o755 if info.mode & 0o111 else 0o644)
    if len(roots) != 1: raise ValueError('archive is empty')
    return destination / next(iter(roots))


def verify_checksums(root):
    listed = {}
    for line in (root / 'SHA256SUMS').read_text().splitlines():
        expected, name = line.split('  ', 1)
        path = PurePosixPath(name)
        if path.is_absolute() or '..' in path.parts or name in listed:
            raise ValueError('invalid checksum path')
        target = root.joinpath(*path.parts)
        if not target.is_file() or target.is_symlink() or sha(target) != expected:
            raise ValueError('payload checksum mismatch: ' + name)
        listed[name] = expected
    actual = {p.relative_to(root).as_posix() for p in root.rglob('*') if p.is_file()}
    if actual != set(listed) | {'SHA256SUMS'}: raise ValueError('payload checksum inventory mismatch')
    return len(listed)


def notices(root, stage, metadata, sysroot):
    packages = {p['id']: p for p in metadata['packages']}
    nodes = {n['id']: n for n in metadata['resolve']['nodes']}
    pending = [p['id'] for p in packages.values() if p['name'] in ('rava-cli', 'rava-lsp', 'rava-runtime')]
    visited = set()
    while pending:
        package = pending.pop()
        if package in visited: continue
        visited.add(package)
        pending.extend(dep['pkg'] for dep in nodes[package]['deps']
                       if any(kind['kind'] != 'dev' for kind in dep['dep_kinds']))
    rows = []
    for identifier in sorted(visited):
        package = packages[identifier]
        directory = Path(package['manifest_path']).parent
        vendored = directory.resolve().is_relative_to((root / 'third-party').resolve())
        if not package['source'] and not vendored: continue
        package_source = package['source'] or 'path+' + directory.relative_to(root).as_posix()
        files = {path for path in directory.iterdir() if path.is_file()
                 and path.name.upper().startswith(('LICENSE', 'LICENCE', 'COPYING', 'NOTICE', 'UNLICENSE'))}
        if package['license_file']: files.add(directory / package['license_file'])
        notice_root = directory
        if not files:
            fallback = ('symphonia-0.5.5' if package['name'].startswith('symphonia') and package['version'] == '0.5.5'
                        else 'defmt-parser-1.0.0' if package['name'] == 'defmt-parser' and package['version'] == '1.0.0' else None)
            if fallback:
                notice_root = root / 'docs/third-party' / fallback
                files = set(notice_root.glob('LICENSE*'))
        if not package['license'] or not files: raise ValueError('missing dependency notices: ' + package['name'])
        if vendored:
            files.update(path for path in (directory / 'PROVENANCE.md', directory / 'PATCHES.md') if path.is_file())
        relative = Path('share/rava/notices/dependencies') / (package['name'] + '-' + package['version'])
        copied = []
        for path in sorted(files):
            if not path.resolve().is_relative_to(notice_root.resolve()) or path.stat().st_size > 4 * 1024 * 1024:
                raise ValueError('invalid dependency notice')
            target = stage / relative / path.name; target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target); target.chmod(0o644)
            copied.append({'path': str(relative / path.name), 'sha256': sha(target)})
        rows.append({'name': package['name'], 'version': package['version'],
                     'license': package['license'], 'source': package_source,
                     'repository': package['repository'], 'source_archive': 'https://crates.io/api/v1/crates/' + package['name'] + '/' + package['version'] + '/download', 'files': copied})
    # Public suffix data is compiled into the HTTP client independently of crate notices.
    suffix = root / 'stdlib/http'
    suffix_record = json.loads((suffix / 'inputs.json').read_text())
    if sha(suffix / 'public_suffix_list.dat') != suffix_record['sha256']:
        raise ValueError('public suffix data differs from its pinned identity')
    relative = Path('share/rava/notices/data/public-suffix-list')
    copied = []
    for name in ('LICENSE', 'inputs.json', 'public_suffix_list.dat'):
        target = stage / relative / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(suffix / name, target)
        target.chmod(0o644)
        copied.append({'path': str(relative / name), 'sha256': sha(target)})
    rows.append({'name': 'public-suffix-list', 'version': suffix_record['version'],
                 'license': suffix_record['license'], 'source': suffix_record['source'],
                 'repository': 'https://github.com/publicsuffix/list',
                 'source_archive': suffix_record['source'], 'files': copied})
    rust = Path(sysroot) / 'share/doc/rust'
    rust_files = [rust / 'COPYRIGHT.html', rust / 'COPYRIGHT-library.html', *sorted((rust / 'licenses').glob('*.txt'))]
    if len(rust_files) < 3 or not all(path.is_file() for path in rust_files):
        raise ValueError('Rust standard library notices missing')
    target = stage / 'share/rava/notices/rust'; target.mkdir(parents=True)
    for path in rust_files: shutil.copyfile(path, target / path.name)
    save(stage / 'share/rava/notices/dependencies.json', rows)
    return len(rows)


def frames(messages):
    parts = []
    for message in messages:
        data = json.dumps(message).encode()
        parts.append(('Content-Length: %d\r\n\r\n' % len(data)).encode() + data)
    return b''.join(parts)


def read_frames(raw):
    replies = []
    while raw:
        header, raw = raw.split(b'\r\n\r\n', 1)
        size = int(header.removeprefix(b'Content-Length: '))
        if size < 0 or size > len(raw): raise ValueError('truncated LSP response')
        replies.append(json.loads(raw[:size])); raw = raw[size:]
    return replies


def mismatched_runtime(data, bridge_digest):
    """Alter only the digest-qualified symbol, preserving the archive's layout."""
    if len(bridge_digest) != 64 or any(c not in '0123456789abcdef' for c in bridge_digest):
        raise ValueError('invalid runtime bridge digest')
    symbol = ('rava_standard_bridge_' + bridge_digest).encode()
    if symbol not in data:
        raise ValueError('matching runtime bridge symbol missing')
    other = ('1' if bridge_digest == '0' * 64 else '0') * 64
    return data.replace(symbol, ('rava_standard_bridge_' + other).encode())


def check_standard_lsp_features(results, operations):
    """Require installed public editor features from this stdio session."""
    completion, hover, signature = (results.get(identifier) for identifier in (8, 9, 10))
    if not isinstance(completion, dict) or not isinstance(completion.get('items'), list):
        raise ValueError('installed LSP standard-library completion missing')
    labels = {item.get('label') for item in completion['items'] if isinstance(item, dict) and isinstance(item.get('label'), str)}
    if not operations or not operations <= labels:
        raise ValueError('installed LSP standard-library public completion incomplete')
    contents = hover.get('contents') if isinstance(hover, dict) else None
    value = contents.get('value') if isinstance(contents, dict) else None
    if not isinstance(value, str) or 'grapheme count' not in value or not re.search(r'\bNat\b', value):
        raise ValueError('installed LSP standard-library public hover missing')
    signatures = signature.get('signatures') if isinstance(signature, dict) else None
    expected = {'label': 'Strings.grapheme count\n(of: String)\n→ Nat',
                'parameters': [{'label': 'of: String'}]}
    if (signatures != [expected] or signature.get('activeSignature') != 0
            or signature.get('activeParameter') != 0):
        raise ValueError('installed LSP standard-library public signature differs')
    if '_rava_' in json.dumps([completion, hover, signature]):
        raise ValueError('installed LSP exposes a private standard intrinsic')
    return {'completion_operations': len(operations), 'public_hover': True,
            'public_signature': True, 'private_intrinsics_hidden': True}


E02_EDITOR_CALLS = (
    ('Rava.Arguments', 'Args', 'argument strings', 'app.rava', 'arguments'),
    ('Rava.Codec', 'Codecs', 'decode integer', 'configuration.rava', 'raw'),
    ('Rava.Json', 'Jsons', 'json tree', 'app.rava', 'document'),
)
E02_EDITOR_TYPES = {
    'Rava.Arguments': ('Arguments', 'Outcome of (List of String) because ArgumentIssue',
                       'Outcome of (List of String) because Rava.Arguments.ArgumentIssue'),
    'Rava.Codec': ('DataNode', 'Outcome of Int because FieldFailure',
                  'Outcome of Int because (Rava.Failure.Failure of (Rava.Codec.FieldIssue, Rava.Codec.CodecContext))'),
    'Rava.Json': ('Json', 'DataTree', 'DataTree'),
}


def e02_lsp_messages(package):
    """Use the checked composition package as the installed editor document."""
    messages = [dict(jsonrpc='2.0', id=1, method='initialize', params={}),
                dict(jsonrpc='2.0', method='initialized', params={})]
    texts = {name: (package / name).read_text() for name in ('app.rava', 'configuration.rava')}
    for name, text in texts.items():
        messages.append(dict(jsonrpc='2.0', method='textDocument/didOpen', params={
            'textDocument': {'uri': (package / name).as_uri(), 'languageId': 'rava',
                             'version': 1, 'text': text}}))
    def at(name, offset):
        prefix = texts[name][:offset]
        return {'textDocument': {'uri': (package / name).as_uri()}, 'position': {
            'line': prefix.count('\n'), 'character': len(prefix.rsplit('\n', 1)[-1].encode('utf-16-le')) // 2}}
    for index, (_, alias, operation, name, argument) in enumerate(E02_EDITOR_CALLS):
        start = texts[name].index(f'{alias}.{operation}(from: {argument})')
        for delta, method, offset in (
            (0, 'completion', start + len(alias) + 1),
            (1, 'hover', start), (2, 'definition', start + len(alias) + 1),
            (3, 'signatureHelp', start + len(f'{alias}.{operation}(from: ')),
        ):
            messages.append(dict(jsonrpc='2.0', id=10 + index * 4 + delta,
                                 method='textDocument/' + method, params=at(name, offset)))
    name = 'configuration.rava'
    offset = texts[name].index('Failures.Failure of')
    for identifier, method in ((30, 'definition'), (31, 'hover')):
        messages.append(dict(jsonrpc='2.0', id=identifier, method='textDocument/' + method,
                             params=at(name, offset + len('Failures.'))))
    messages.extend([dict(jsonrpc='2.0', id=99, method='shutdown', params=None),
                     dict(jsonrpc='2.0', method='exit')])
    return messages


def check_e02_lsp_features(replies, standard_root):
    results = {row['id']: row.get('result') for row in replies if 'id' in row}
    if (not results.get(1, {}).get('capabilities', {}).get('hoverProvider') or
            99 not in results or any('error' in row for row in replies)):
        raise ValueError('installed E02 LSP lifecycle incomplete')
    for row in replies:
        if row.get('method') == 'textDocument/publishDiagnostics' and row['params']['diagnostics']:
            raise ValueError('installed E02 LSP composition diagnostics')
    def definition(value, module):
        values = value if isinstance(value, list) else [value]
        uri = (standard_root / (module.replace('.', '/') + '.rava')).resolve().as_uri()
        return any(isinstance(item, dict) and item.get('uri', item.get('targetUri')) == uri
                   for item in values)
    modules = []
    for index, (module, alias, operation, _, _) in enumerate(E02_EDITOR_CALLS):
        completion, hover, location, signature = (results.get(10 + index * 4 + n) for n in range(4))
        labels = {item.get('label') for item in completion.get('items', [])} if isinstance(completion, dict) else set()
        if not set(E02_OPERATIONS[module]) <= labels:
            raise ValueError('installed E02 LSP public completion incomplete: ' + module)
        text = hover.get('contents', {}).get('value', '') if isinstance(hover, dict) else ''
        signatures = signature.get('signatures', []) if isinstance(signature, dict) else []
        parameter, result, hover_result = E02_EDITOR_TYPES[module]
        expected = {'label': f'{alias}.{operation}\n(from: {parameter})\n→ {result}',
                    'parameters': [{'label': 'from: ' + parameter}]}
        if (not text.startswith(f'{module}.{operation}\n(from: {parameter})\n→ {hover_result}\n\n') or
                not definition(location, module) or signatures != [expected] or
                signature.get('activeSignature') != 0 or signature.get('activeParameter') != 0):
            raise ValueError('installed E02 LSP public declaration differs: ' + module)
        if '_rava_' in json.dumps([completion, hover, location, signature]):
            raise ValueError('installed E02 LSP exposes a private intrinsic')
        modules.append({'module': module, 'completion_operations': len(E02_OPERATIONS[module]),
                        'hover': text, 'signature': signatures[0], 'definition_navigation': True})
    failure = results.get(31)
    if not definition(results.get(30), 'Rava.Failure') or 'Failure' not in json.dumps(failure) or '_rava_' in json.dumps(failure):
        raise ValueError('installed E02 LSP Failure identity missing')
    return {'status': 'passed', 'modules': modules, 'failure_definition': True,
            'private_intrinsics_hidden': True}


def verify_native_sdk(installed):
    """The installed adapter SDK is the closure release.json identifies
    (Design 111, decision 3): compositions build from it."""
    record = json.loads((installed / 'release.json').read_text())
    native_sdk = record['native_sdk']
    closure = sdk_inventory.record(installed / native_sdk['path'], record['target'])
    if sdk_inventory.digest(closure) != native_sdk['inventory']:
        raise ValueError('installed adapter SDK differs from release.json native_sdk')
    return native_sdk


def settle_standard_native(binary, expected, standard_root, relocated, call):
    """Run one relocated program without its source or installed library, then retire it.

    The caller has removed the program source. Restore the library even if execution fails;
    a failed executable stays available to a caller retaining its qualification directory.
    """
    aside = standard_root.with_name(standard_root.name + ' moved aside')
    if aside.exists() or relocated.exists():
        raise ValueError('native settlement destination already exists')
    standard_root.rename(aside)
    try:
        binary.rename(relocated)
        call([relocated], expected=expected)
    finally:
        aside.rename(standard_root)
    relocated.unlink()


def qualify(bundle, out, env, native_flag):
    # TemporaryDirectory owns the entire experiment; no checkout file is used.
    with tempfile.TemporaryDirectory(prefix='rava clean installation ') as folder:
        temporary = Path(folder).resolve()
        installed = extract(bundle, temporary / 'extracted files')
        count = verify_checksums(installed)
        expected_version = json.loads((installed / 'release.json').read_text())['version']
        verify_native_sdk(installed)
        work = temporary / 'work outside checkout'; work.mkdir()
        compiler = installed / 'bin/rava'
        environment = {k: v for k, v in env.items() if not k.startswith(('RAVA_', 'CARGO_'))}
        environment['PATH'] = str(installed / 'bin') + os.pathsep + env.get('PATH', '')
        rows = []
        def invoke(label, command, expected=None, stdin=None, *, success=True, diagnostic=None, expected_exit=None, e02=False):
            if expected_exit is not None:
                if type(expected_exit) is not int or expected_exit not in (0, 1):
                    raise ValueError('unsupported expected exit status')
                success = expected_exit == 0
            try:
                record, stdout, stderr = run_process(command, work, environment, out / label, stdin_path=stdin,
                                                      **({'timeout': 180, 'log_limit': E02_LOG_LIMIT} if e02 else {}))
            except ProcessFailure as failure:
                record = failure.record
                # Expected diagnostic failures must exit normally; timeout, signal,
                # logging overflow and process settlement failures remain failures.
                code = record.get('exit_code', 0)
                if (success or code <= 0 or record.get('error') != f'process exited {code}'
                        or (expected_exit is not None and code != expected_exit)):
                    raise
                stdout = (out / label / 'stdout.log').read_bytes()
                stderr = (out / label / 'stderr.log').read_bytes()
            else:
                if not success:
                    raise ValueError('clean installation unexpectedly accepted: ' + label)
            if diagnostic is not None:
                diagnostics = json.loads(stderr).get('diagnostics', [])
                if not any(row['code'] == diagnostic for row in diagnostics):
                    raise ValueError('clean installation diagnostic mismatch: ' + label)
            expected_bytes = expected.encode() if isinstance(expected, str) else expected
            if ((success or expected_exit is not None) and stderr) or (expected_bytes is not None and stdout != expected_bytes):
                raise ValueError('clean installation output mismatch: ' + label)
            rows.append({'label': label, 'expected_success': success,
                         **({'expected_exit': expected_exit} if expected_exit is not None else {}), **record})
            return stdout if success or expected_exit is not None else stderr
        version = invoke('version', [compiler, '--version']).decode()
        if not version.startswith('rava ' + expected_version + ' '):
            raise ValueError('release version mismatch')
        for name, _, expected in CORPUS:
            source = installed / 'share/rava/examples' / (name + '.rava')
            data = json.loads(invoke(name + '-check', [compiler, 'check', source, '--json']))
            if not data['success']: raise ValueError('installed check failed')
            explanation = json.loads(invoke(name + '-explain', [compiler, 'explain', source, '--json']))
            if not explanation['verified'] or not explanation['facts']: raise ValueError('installed explanation empty')
            formatted = work / (name + '.rava')
            formatted.write_bytes(invoke(name + '-format', [compiler, 'format', source, '--stdout']))
            invoke(name + '-format-check', [compiler, 'format', formatted, '--check'])
            invoke(name + '-reference', [compiler, 'reference', formatted], expected)
            binary = work / name
            build = json.loads(invoke(name + '-build', [compiler, 'build', formatted, '-o', binary, '--json']))
            if build['native_optimization'] != native_flag: raise ValueError('native optimization identity mismatch')
            formatted.unlink()
            relocated = temporary / ('relocated ' + name); binary.rename(relocated)
            invoke(name + '-native-relocated', [relocated], expected)
            relocated.unlink()
        standard_source = work / 'standard-library.rava'
        standard_root = installed / 'share/rava/stdlib'
        standard_catalog = json.loads((standard_root / 'catalog.json').read_text())
        cases = load_operation_matrix(installed / 'share/rava/qualification/standard-string.json',
                                      standard_root / 'bridge-signatures.json')
        sequence = 0
        def standard_call(command, **kwargs):
            nonlocal sequence
            label = f'standard-case-{sequence:04d}'
            sequence += 1
            result = invoke(label, command, **kwargs)
            if len(command) > 1 and command[1] == 'build':
                if json.loads(result)['native_optimization'] != native_flag:
                    raise ValueError('standard build optimization identity mismatch')
            return result
        settled_standard = 0
        def settle_standard(binary, expected):
            nonlocal settled_standard
            index = settled_standard
            settle_standard_native(binary, expected, standard_root,
                                   temporary / f'relocated-standard-{index}',
                                   lambda command, **kwargs: invoke(
                                       f'standard-native-without-sources-{index}', command, **kwargs))
            settled_standard += 1
        _, standard_binaries = verify_operations(cases, compiler, work, standard_call, native=True,
                                                 settle=settle_standard)
        if standard_binaries or settled_standard != len(cases):
            raise ValueError('standard native settlement incomplete')
        standard_source.write_text(STANDARD_SMOKE)
        standard_check = json.loads(invoke('standard-check', [compiler, 'check', standard_source, '--json']))
        if not standard_check['success']:
            raise ValueError('installed standard-library check failed')
        standard_target = standard_root / 'Rava/String.rava'
        standard_bytes = standard_target.read_bytes()
        invoke('standard-format-readonly', [compiler, 'format', standard_target, '--json'],
               success=False, diagnostic='E_IO')
        if standard_target.read_bytes() != standard_bytes:
            raise ValueError('installed formatter changed standard source')

        package = work / 'package'; package.mkdir()
        manifest = package / 'rava.toml'
        manifest.write_text("[project]\nname='release-standard'\nlanguage='0.0.1'\nunicode='16.0.0'\n"
                            "markdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='app.rava'\n"
                            "[standard]\nmodules=['Rava.String']\n")
        (package / 'app.rava').write_text('domain App\n' + STANDARD_SMOKE)
        invoke('standard-package-check', [compiler, 'check', '--manifest', manifest, '--json'])
        invoke('standard-package-format', [compiler, 'format', '--manifest', manifest, '--json'])
        if standard_target.read_bytes() != standard_bytes:
            raise ValueError('package formatter changed installed standard source')
        if (package / 'rava.lock').exists():
            raise ValueError('package check implicitly published a lock')
        invoke('standard-package-missing-lock', [compiler, 'check', '--manifest', manifest, '--locked', '--json'],
               success=False, diagnostic='E_LOCK_MISSING')
        invoke('standard-package-lock', [compiler, 'lock', '--manifest', manifest, '--json'])
        lock_bytes = (package / 'rava.lock').read_bytes()
        lock = json.loads(lock_bytes)
        if (lock['lock_version'] != 2 or lock['standard']['bridge_digest'] != standard_catalog['bridge_digest']
                or lock['standard']['bundle_digest'] != digest((standard_root / 'catalog.json').read_bytes())
                or lock['standard']['selected'] != ['Rava.String']
                or lock['modules']['Rava.String']['origin'] != 'standard'
                or str(installed).encode() in lock_bytes or str(work).encode() in lock_bytes):
            raise ValueError('installed package lock identity mismatch')
        invoke('standard-package-locked-check', [compiler, 'check', '--manifest', manifest, '--locked', '--json'])
        invoke('standard-package-locked-reference', [compiler, 'reference', '--manifest', manifest, '--locked'], '1\n')
        package_binary = work / 'standard-package'
        package_build = json.loads(invoke('standard-package-locked-build',
            [compiler, 'build', '--manifest', manifest, '--locked', '-o', package_binary, '--json']))
        if package_build['native_optimization'] != native_flag:
            raise ValueError('standard package optimization identity mismatch')
        if (package / 'rava.lock').read_bytes() != lock_bytes:
            raise ValueError('locked commands changed the lock')
        standard_binaries.append((package_binary, b'1\n'))
        stale = dict(lock)
        stale['standard'] = {**lock['standard'], 'bridge_digest': '0' * 64}
        (package / 'rava.lock').write_text(json.dumps(stale))
        invoke('standard-package-stale-lock', [compiler, 'check', '--manifest', manifest, '--locked', '--json'],
               success=False, diagnostic='E_LOCK_STALE')
        (package / 'rava.lock').write_bytes(lock_bytes)

        runtime = installed / 'bin/librava_runtime.a'
        runtime_bytes = runtime.read_bytes()
        mismatch_output = work / 'wrong-runtime-program'
        try:
            runtime.write_bytes(mismatched_runtime(runtime_bytes, standard_catalog['bridge_digest']))
            failure = invoke('standard-wrong-runtime',
                [compiler, 'build', standard_source, '-o', mismatch_output, '--json'],
                success=False, diagnostic='E_TOOLCHAIN')
            if (mismatch_output.exists() or b'link native executable' not in failure
                    or ('rava_standard_bridge_' + standard_catalog['bridge_digest']).encode() not in failure):
                raise ValueError('mismatched runtime must fail at the qualified bridge symbol')
        finally:
            runtime.write_bytes(runtime_bytes)
        standard_binary = work / 'standard-program'
        standard_build = json.loads(invoke('standard-restored-runtime-build',
            [compiler, 'build', standard_source, '-o', standard_binary, '--json']))
        if standard_build['native_optimization'] != native_flag:
            raise ValueError('restored runtime optimization identity mismatch')
        standard_binaries.append((standard_binary, b'1\n'))
        e02_sequence = 0
        def e02_call(command, **kwargs):
            nonlocal e02_sequence
            label = f'e02-{e02_sequence:04d}'
            e02_sequence += 1
            return invoke(label, command, e02=True, **kwargs)
        e02_work = work / 'e02'
        e02_work.mkdir()
        e02_report, e02_binaries = verify_e02(
            compiler, runtime, standard_root, installed / 'share/rava/qualification/e02',
            e02_work, e02_call,
            identity={'bundle_digest': sha(standard_root / 'catalog.json'),
                      'bridge_digest': standard_catalog['bridge_digest']})
        uri = (work / 'language-server.rava').as_uri()
        text = STANDARD_SMOKE
        expected_uri = standard_target.as_uri()
        document = {'textDocument': {'uri': expected_uri}}
        def source_at(needle):
            prefix = text[:text.index(needle)]
            return {'textDocument': {'uri': uri}, 'position': {
                'line': prefix.count('\n'),
                'character': len(prefix.rsplit('\n', 1)[-1].encode('utf-16-le')) // 2}}
        messages = [dict(jsonrpc='2.0', id=1, method='initialize', params={}),
                    dict(jsonrpc='2.0', method='initialized', params={}),
                    dict(jsonrpc='2.0', method='textDocument/didOpen', params={'textDocument': {'uri': uri, 'languageId': 'rava', 'version': 1, 'text': text}}),
                    dict(jsonrpc='2.0', id=2, method='textDocument/documentSymbol', params={'textDocument': {'uri': uri}}),
                    dict(jsonrpc='2.0', id=8, method='textDocument/completion', params=source_at('grapheme count(of:')),
                    dict(jsonrpc='2.0', id=9, method='textDocument/hover', params=source_at('Strings.grapheme')),
                    dict(jsonrpc='2.0', id=10, method='textDocument/signatureHelp', params=source_at('"e\u0301"')),
                    dict(jsonrpc='2.0', id=4, method='textDocument/definition', params={'textDocument': {'uri': uri}, 'position': {'line': 3, 'character': 25}}),
                    dict(jsonrpc='2.0', method='textDocument/didOpen', params={'textDocument': {'uri': expected_uri, 'languageId': 'rava', 'version': 1, 'text': standard_bytes.decode()}}),
                    dict(jsonrpc='2.0', id=5, method='textDocument/formatting', params={**document, 'options': {'tabSize': 2, 'insertSpaces': True}}),
                    dict(jsonrpc='2.0', id=6, method='textDocument/codeAction', params={**document, 'range': {'start': {'line': 0, 'character': 0}, 'end': {'line': 0, 'character': 0}}, 'context': {'diagnostics': []}}),
                    dict(jsonrpc='2.0', method='textDocument/didChange', params={'textDocument': {'uri': expected_uri, 'version': 2}, 'contentChanges': [{'text': 'domain Forged\n'}]}),
                    dict(jsonrpc='2.0', id=7, method='textDocument/definition', params={'textDocument': {'uri': uri}, 'position': {'line': 3, 'character': 25}}),
                    dict(jsonrpc='2.0', id=3, method='shutdown', params=None),
                    dict(jsonrpc='2.0', method='exit')]
        protocol = work / 'lsp-input'; protocol.write_bytes(frames(messages))
        replies = read_frames(invoke('lsp', [installed / 'bin/rava-lsp'], stdin=protocol))
        results = {r['id']: r.get('result') for r in replies if 'id' in r}
        if not results.get(1, {}).get('capabilities', {}).get('documentHighlightProvider') or not results.get(2) or 3 not in results:
            raise ValueError('installed LSP lifecycle incomplete')
        for identifier in (4, 7):
            definitions = results.get(identifier)
            definitions = definitions if isinstance(definitions, list) else [definitions]
            if not any(isinstance(item, dict) and item.get('uri', item.get('targetUri')) == expected_uri for item in definitions):
                raise ValueError('installed LSP standard-library definition missing')
        standard_editor = check_standard_lsp_features(results, {case['operation'] for case in cases})
        formatting = next((reply for reply in replies if reply.get('id') == 5), {})
        if (formatting.get('error', {}).get('code') != -32803 or 'read-only' not in json.dumps(formatting)
                or results.get(6) != [] or standard_target.read_bytes() != standard_bytes):
            raise ValueError('installed LSP standard-library write protection failed')
        e02_protocol = work / 'e02-lsp-input'
        e02_protocol.write_bytes(frames(e02_lsp_messages(e02_work / 'e02-application')))
        e02_replies = read_frames(invoke('e02-lsp', [installed / 'bin/rava-lsp'], stdin=e02_protocol))
        e02_editor = check_e02_lsp_features(e02_replies, standard_root)
        # String and E02 operation programs already ran without their sources and the
        # installed payload as each was built. Finish the retained application programs.
        standard_source.unlink()
        shutil.rmtree(package)
        # Remove every E02 source copy while preserving only its native outputs.
        for source in e02_work.rglob('*.rava'):
            source.unlink()
        shutil.rmtree(installed / 'share/rava/qualification/e02')
        shutil.rmtree(standard_root)
        for index, (binary, output) in enumerate(standard_binaries, start=settled_standard):
            relocated = temporary / f'relocated-standard-{index}'
            binary.rename(relocated)
            invoke(f'standard-native-without-sources-{index}', [relocated], output)
            relocated.unlink()
        e02_removed, e02_relocated = [], {}
        for index, (binary, arguments, output) in enumerate(e02_binaries):
            if binary not in e02_relocated:
                relocated = temporary / f'relocated-e02-{index}'
                binary.rename(relocated)
                e02_relocated[binary] = relocated
            relocated = e02_relocated[binary]
            actual = invoke(f'e02-native-without-sources-{index}',
                            [relocated, *[os.fsdecode(arg) for arg in arguments]], output)
            e02_removed.append({'binary_sha256': sha(relocated), 'stdout_sha256': digest(actual),
                                'arguments_hex': [arg.hex() for arg in arguments]})
        for relocated in e02_relocated.values():
            relocated.unlink()
        e02_report['source_removed_native'] = {'status': 'passed', 'cases': len(e02_removed),
                                                'results': e02_removed}
        editor = installed / 'share/rava/editor'
        invoke('editor-prepare', [sys.executable, '-B', editor / 'prepare.py'])
        manifest = (editor / 'zed-rava/extension.toml').read_text()
        if '@@' in manifest or (editor / 'grammar-local').as_uri() not in manifest:
            raise ValueError('editor preparation failed')
        if not (editor / 'tree-sitter-rava/src/tree_sitter/LICENSE').is_file():
            raise ValueError('Tree-sitter header license missing')
        for name in ['highlights', 'indents', 'outline', 'injections', 'textobjects', 'runnables']:
            if not (editor / 'zed-rava/languages/rava' / (name + '.scm')).is_file():
                raise ValueError('editor query missing: ' + name)
        from qualify_stdlib import release_e02_process_logs
        e02_logs = release_e02_process_logs(out, rows)
        return {'status': 'passed', 'payload_files_verified': count, 'checks': len(rows),
                'commands': rows, 'lsp_responses': len(replies), 'workspace': 'fresh directory outside checkout',
                'standard_library': {'profile': standard_catalog['unicode_profile'],
                                     'bridge_digest': standard_catalog['bridge_digest'],
                                     'operation_cases': len(cases), 'operations': len({case['operation'] for case in cases}),
                                     'engines': ['reference', 'native'], 'package_lock_schema': 2,
                                     'mismatched_runtime_rejected': True, 'installed_sources_readonly': True,
                                     'definition_navigation': True, 'editor_features': standard_editor,
                                     'source_removed_before_execution': True},
                'e02': e02_report,
                'e02_editor': e02_editor,
                'e02_process_logs': e02_logs,
                'editor': 'prepared and structurally checked', 'source_removed_before_native_execution': True}


def write_summary(out, report):
    """The run's outcome bound to its complete report, which grows with the library.

    Readers that need only the outcome and the archive read this small file and
    compare the report's bytes with its digest (Design 116, decision 4)."""
    complete = out / 'report.json'
    summary = {'schema': 'rava.release-summary', 'version': 1,
               **{key: report[key] for key in ('status', 'target', 'source', 'archive') if key in report},
               'report': {'sha256': sha(complete), 'bytes': complete.stat().st_size}}
    save(out / 'summary.json', summary)


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--workspace', type=Path, default=Path(__file__).resolve().parent.parent)
    p.add_argument('--source-manifest', type=Path)
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--native-optimization', choices=['-O0', '-O2'], required=True)
    a = p.parse_args(argv)
    root, out = a.workspace.resolve(), a.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    report = {'status': 'running', 'started_at': datetime.now(timezone.utc).isoformat()}
    save(out / 'report.json', report)
    try:
        env = release_environment()
        identity = source_identity(root, a.source_manifest)
        save(out / 'source.json', identity)
        report['source'] = {k: v for k, v in identity.items() if k != 'files'}
        rust = text_command(['rustc', '-vV'], root, env)
        target = next(line.split(': ', 1)[1] for line in rust.splitlines() if line.startswith('host:'))
        if target not in TARGETS: raise ValueError('release target unsupported')
        epoch = (json.loads(a.source_manifest.read_text())['timestamp'] if a.source_manifest
                 else int(text_command(['git', 'show', '-s', '--format=%ct', 'HEAD'], root, env)))
        metadata = json.loads(text_command(['cargo', 'metadata', '--frozen', '--offline', '--format-version', '1', '--filter-platform', target], root, env))
        sysroot = text_command(['rustc', '--print', 'sysroot'], root, env).strip()
        cargo_home = env.get('CARGO_HOME') or str(Path(env.get('HOME', '~')).expanduser() / '.cargo')
        build_env = remap_paths(env, root, metadata['target_directory'], cargo_home, sysroot)
        report['build'], _, _ = run_process(['cargo', 'build', '--workspace', '--release', '--frozen'], root, build_env, out / 'build', timeout=1200)
        version = release_version(metadata)
        report['version'] = version
        artifacts = Path(metadata['target_directory']) / 'release'
        stage = out / ('rava-' + version + '-' + target); (stage / 'bin').mkdir(parents=True)
        artifact_data = {}
        for name in ['rava', 'rava-lsp', 'librava_runtime.a']:
            source = artifacts / name; destination = stage / 'bin' / name
            shutil.copyfile(source, destination); destination.chmod(0o644 if name.endswith('.a') else 0o755)
            artifact_data[name] = {'sha256': sha(destination), 'bytes': destination.stat().st_size}
        standard_destination = stage / 'share/rava/stdlib'
        standard_destination.parent.mkdir(parents=True, exist_ok=True)
        payload_tool = artifacts / 'rava-stdlib-payload'
        standard_identity = json.loads(text_command([payload_tool, '--json'], root, env))
        report['standard_library_stage'], _, _ = run_process(
            [payload_tool, '--write', standard_destination], root, env, out / 'standard-library-stage')
        text_command([payload_tool, '--check', standard_destination], root, env)
        for name in identity['files']:
            if name.startswith(('editors/zed-rava/', 'editors/tree-sitter-rava/')):
                if name.startswith('editors/zed-rava/scripts/'): continue
                destination = stage / 'share/rava/editor' / name.removeprefix('editors/')
                destination.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(root / name, destination); destination.chmod(0o644)
        shutil.copyfile(root / 'tools/release_editor.py', stage / 'share/rava/editor/prepare.py')
        examples = stage / 'share/rava/examples'; examples.mkdir(parents=True)
        for name, source, _ in CORPUS: shutil.copyfile(root / source, examples / (name + '.rava'))
        matrix = stage / 'share/rava/qualification/standard-string.json'
        matrix.parent.mkdir(parents=True)
        shutil.copyfile(root / 'crates/rava-compiler/tests/fixtures/standard-string.json', matrix)
        load_operation_matrix(matrix, standard_destination / 'bridge-signatures.json')
        shutil.copytree(root / 'examples/complete/e02', stage / 'share/rava/qualification/e02')
        # Design 111, decision 3: the adapter SDK source closure compositions
        # build from, identified by its inventory digest (Toolchain.native_sdk).
        sdk_destination = stage / 'share/rava/sdk'
        report['adapter_sdk'], _, _ = run_process(
            [sys.executable, '-B', root / 'tools/native_host/make_sdk.py', '--workspace', root,
             '--output', sdk_destination], root, env, out / 'adapter-sdk', timeout=1200)
        sdk_record = sdk_inventory.record(sdk_destination, target)
        native_sdk = {'path': 'share/rava/sdk', 'inventory': sdk_inventory.digest(sdk_record),
                      'files': len(sdk_record['files']),
                      'bytes': sum(row['length'] for row in sdk_record['files'])}
        count = notices(root, stage, metadata, sysroot)
        for name in ('LICENSE-MIT', 'LICENSE-APACHE'):
            shutil.copyfile(root / name, stage / name)
        (stage / 'README.md').write_text((root / 'docs/guides/RELEASE.md').read_text())
        release = {'version': version, 'target': target, 'qualified_platform': platform.platform(),
                   'libc': list(platform.libc_ver()), 'source': report['source'], 'source_timestamp': epoch,
                   'rust': rust, 'clang': text_command([env.get('RAVA_CLANG', 'clang'), '--version'], root, env),
                   'native_optimization': a.native_optimization, 'rust_profile': 'release',
                   'artifacts': artifact_data, 'third_party_packages': count,
                   'standard_library': standard_identity,
                   'native_sdk': native_sdk,
                   'requirements': ['platform Clang for native builds', 'Python 3.9+ and Git for editor preparation', 'Zed development extension prerequisites'],
                   'license': 'MIT OR Apache-2.0',
                   'distribution': 'local qualification candidate'}
        save(stage / 'release.json', release)
        report['configuration_base'] = base_release(
            stage, target, stage / 'share/rava/configuration-base')
        checksums = ''.join(sha(path) + '  ' + path.relative_to(stage).as_posix() + '\n'
                            for path in sorted(stage.rglob('*')) if path.is_file())
        (stage / 'SHA256SUMS').write_text(checksums)
        bundle = out / (stage.name + '.tar.gz')
        archive(stage, bundle, epoch)
        repeated = out / 'repeat.tar.gz'; archive(stage, repeated, epoch)
        if sha(bundle) != sha(repeated): raise ValueError('packaging is not deterministic')
        repeated.unlink()
        checksum = sha(bundle)
        bundle.with_suffix(bundle.suffix + '.sha256').write_text(checksum + '  ' + bundle.name + '\n')
        report.update(target=target, archive={'path': bundle.name, 'sha256': checksum, 'bytes': bundle.stat().st_size},
                      deterministic_packaging=True, release=release)
        report['installation'] = qualify(bundle, out / 'installation', env, a.native_optimization)
        if source_identity(root, a.source_manifest) != identity: raise ValueError('release source changed')
        for name, item in artifact_data.items():
            if sha(artifacts / name) != item['sha256']: raise ValueError('release artifact changed')
        report['status'] = 'passed'
        shutil.rmtree(stage)
    except (Exception, KeyboardInterrupt) as error:
        report.update(status='failed', error=str(error) or type(error).__name__)
    report['finished_at'] = datetime.now(timezone.utc).isoformat()
    save(out / 'report.json', report)
    write_summary(out, report)
    print(json.dumps({k: report[k] for k in ['status', 'target', 'archive', 'error'] if k in report}, indent=2), flush=True)
    return 0 if report['status'] == 'passed' else 1


if __name__ == '__main__': raise SystemExit(main())
