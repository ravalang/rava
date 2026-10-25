"""Verify bundled library identity, delivery and compiler trust boundaries offline."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import sys
import stat
import re
import signal
if sys.version_info < (3, 11):
    raise SystemExit("Rava verification and release tools require Python 3.11 or newer")
import tomllib
from owned_process import ProcessScope, execute_process

ROOT = Path(__file__).resolve().parent.parent
SMOKE = ('import Rava.String as Strings\n\n'
         'def main() ret Nat =\n'
         '  return call Strings.grapheme count(of: "e\u0301")\n')


def canonical(value):
    return (json.dumps(value, sort_keys=True, separators=(',', ':'), ensure_ascii=True) + '\n').encode()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def fields(value, expected):
    if not isinstance(value, dict) or set(value) != set(expected):
        raise ValueError('unknown or missing identity fields')


def parse_json(data):
    def object_pairs(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError('duplicate JSON field: ' + key)
            result[key] = value
        return result
    return json.loads(data, object_pairs_hook=object_pairs)


def relative(path):
    if (not isinstance(path, str) or '\\' in path or '\0' in path
            or any(p in ('', '.', '..') for p in path.split('/'))):
        raise ValueError('invalid input path')
    return path


def read_input(root, path, limit=4 * 1024 * 1024):
    """Open every interior component against a pinned descriptor without links."""
    parts = relative(path).split('/')
    descriptor = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        for part in parts[:-1]:
            child = os.open(part, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=descriptor)
            os.close(descriptor)
            descriptor = child
        file = os.open(parts[-1], os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=descriptor)
        with os.fdopen(file, 'rb') as stream:
            metadata = os.fstat(stream.fileno())
            if not stat.S_ISREG(metadata.st_mode) or metadata.st_size > limit:
                raise ValueError('input must be a bounded regular file: ' + path)
            data = stream.read(limit + 1)
            if len(data) > limit:
                raise ValueError('input exceeds size limit: ' + path)
            return data
    finally:
        os.close(descriptor)


def checked_input(root, row):
    fields(row, ('path', 'url', 'bytes', 'sha256'))
    identity_row(row)
    data = read_input(root, row['path'])
    if len(data) != row['bytes'] or digest(data) != row['sha256']:
        raise ValueError('input identity differs: ' + row['path'])
    return data


def identity_row(row):
    if (type(row['bytes']) is not int or not 0 < row['bytes'] <= 4 * 1024 * 1024
            or not isinstance(row['sha256'], str) or not re.fullmatch('[0-9a-f]{64}', row['sha256'])
            or not isinstance(row['url'], str) or not row['url'].startswith('https://')):
        raise ValueError('invalid pinned input identity')


def ascii_fold(value):
    return value.translate(str.maketrans('ABCDEFGHIJKLMNOPQRSTUVWXYZ', 'abcdefghijklmnopqrstuvwxyz'))


def unique(values, message):
    if len(values) != len(set(values)):
        raise ValueError(message)


# The accepted Design 69 closed schema-2 ABI. This is the canonical signature-table digest,
# independently pinned beside the Rust build_support::bridge_contract table.
# Formatting of bridge-signatures.json does not change this contract identity.
BRIDGE_SIGNATURE_SHA256 = '1f83bf06f32e220dccdbe5b971b1510bb1a1c31e03192facfabd6e33839127d4'
BRIDGE_CODES = {'Rava.Arguments': range(133, 136), 'Rava.Binary': range(279, 287), 'Rava.Bytes': range(226, 235),
                'Rava.Codec': range(136, 138), 'Rava.Csv': range(324, 326), 'Rava.Files': [*range(328, 352), *range(381, 387), *range(394, 399)], 'Rava.Console': [*range(352, 358), *range(388, 394)], 'Rava.Time': range(358, 381), 'Rava.Toml': range(326, 328),
                'Rava.Environment': [142, 387], 'Rava.Failure': range(0),
                'Rava.IO': [143, *range(149, 155)],
                'Rava.Json': range(138, 140), 'Rava.List': range(236, 238),
                'Rava.Mathematics': range(238, 271), 'Rava.Pattern': range(287, 300), 'Rava.Url': range(300, 315), 'Rava.Http': range(315, 324), 'Rava.HttpClient': [*range(403, 418), *range(459, 464)], 'Rava.HttpServer': [*range(444, 459), *range(464, 469)], 'Rava.Database': range(418, 441), 'Rava.Decisions': range(442, 444), 'Rava.Random': range(140, 142),
                'Rava.Security': range(158, 200), 'Rava.Statistics': range(271, 279),
                'Rava.String': [*range(117, 133), *range(200, 226), 399], 'Rava.Text': [235, 469], 'Rava.Summary': [471],
                'Rava.Work': range(144, 148)}
# The bundled carriers (Design 112): each public type's private kernel.
CARRIER_BINDINGS = {'Rava.Arguments.Arguments': 'KernelArguments',
                    'Rava.Pattern.Pattern': 'KernelPattern',
                    'Rava.Pattern.Replacement': 'KernelReplacement',
                    'Rava.Url.Url': 'KernelUrl',
                    'Rava.Http.HeaderName': 'KernelHeaderName',
                    'Rava.Http.HeaderValue': 'KernelHeaderValue',
                    'Rava.Http.Cookie': 'KernelCookie',
                    'Rava.Random.Generator': 'KernelGenerator',
                    'Rava.Environment.EnvironmentGrant': 'KernelEnvironmentGrant',
                    'Rava.IO.Deadline': 'KernelDeadline',
                    'Rava.Security.Authenticator': 'KernelAuthenticator',
                    'Rava.Security.Digest': 'KernelDigest',
                    'Rava.Security.Identifier': 'KernelIdentifier',
                    'Rava.Security.PasswordRecord': 'KernelPasswordRecord',
                    'Rava.Security.SealedBytes': 'KernelSealedBytes',
                    'Rava.Security.Signature': 'KernelSignature',
                    'Rava.Security.VerificationKey': 'KernelVerificationKey',
                    'Rava.Security.EntropyGrant': 'KernelEntropyGrant',
                    'Rava.Security.SecretGrant': 'KernelSecretGrant',
                    'Rava.Security.SecretExportGrant': 'KernelSecretExportGrant',
                    'Rava.HttpClient.HttpGrant': 'KernelHttpGrant',
                    'Rava.HttpServer.HttpListener': 'KernelHttpListener',
                    'Rava.Database.DatabaseGrant': 'KernelDatabaseGrant'}


# Effect names by bit (rava_core::EFFECT_NAMES); 0.2 adds Environment and Secret.
EFFECTS = ('FileRead', 'FileWrite', 'Network', 'Clock', 'Random', 'Console', 'State', 'Task',
           'Environment', 'Secret')


def effects_valid(effects):
    """Known effect names in bit order; the pinned contract digest fixes the exact lists."""
    return (isinstance(effects, list) and all(effect in EFFECTS for effect in effects)
            and [EFFECTS.index(effect) for effect in effects] == sorted({EFFECTS.index(effect) for effect in effects}))


def signatures_valid(value):
    fields(value, ('bridge_schema', 'modules'))
    if type(value['bridge_schema']) is not int or value['bridge_schema'] != 2:
        raise ValueError('unsupported bridge signature schema')
    modules = value['modules']
    if (not isinstance(modules, list) or not all(isinstance(row, dict) for row in modules)
            or [row.get('module') for row in modules] != sorted(BRIDGE_CODES)):
        raise ValueError('closed bridge module inventory differs')
    all_codes, all_types = [], []
    for module in modules:
        fields(module, ('module', 'operations', 'types'))
        domain = module['module']
        operations = module['operations']
        if (not isinstance(operations, list) or not all(isinstance(row, dict) for row in operations)
                or [row.get('code') for row in operations] != list(BRIDGE_CODES[domain])):
            raise ValueError('closed bridge operation codes differ')
        names = []
        for row in operations:
            fields(row, ('code', 'effects', 'intrinsic', 'name', 'parameters', 'result'))
            if (type(row['code']) is not int or not effects_valid(row['effects'])
                    or not isinstance(row['name'], str) or not re.fullmatch('[a-z0-9]+(?: [a-z0-9]+)*', row['name'])
                    or row['intrinsic'] != '_rava_' + domain.removeprefix('Rava.').lower() + '_' + row['name'].replace(' ', '_')
                    or not isinstance(row['result'], str) or not 0 < len(row['result']) <= 16384):
                raise ValueError('invalid bridge operation')
            names.append(row['name'])
            all_codes.append(row['code'])
            if not isinstance(row['parameters'], list) or not 0 <= len(row['parameters']) <= 5:
                raise ValueError('bridge parameters required')
            labels = []
            for parameter in row['parameters']:
                fields(parameter, ('label', 'type'))
                if not all(isinstance(parameter[key], str) and parameter[key] for key in ('label', 'type')):
                    raise ValueError('invalid bridge parameter')
                labels.append(parameter['label'])
            unique(labels, 'duplicate bridge parameter')
        unique(names, 'duplicate bridge operation')
        if not isinstance(module['types'], list):
            raise ValueError('bridge type layouts required')
        names = []
        for row in module['types']:
            kind = row.get('kind') if isinstance(row, dict) else None
            if kind not in ('record', 'variant', 'opaque'):
                raise ValueError('invalid bridge type kind')
            if kind == 'opaque':
                fields(row, ('kind', 'name', 'binding'))
                if CARRIER_BINDINGS.get(row['name']) != row['binding']:
                    raise ValueError('closed opaque bridge binding differs')
            else:
                member = 'fields' if kind == 'record' else 'cases'
                fields(row, ('kind', 'name', member))
                if not isinstance(row[member], list) or not row[member]:
                    raise ValueError('bridge type members required')
                members = []
                for item in row[member]:
                    key = 'type' if kind == 'record' else 'payload'
                    fields(item, ('name', key))
                    if (not isinstance(item['name'], str) or not item['name']
                            or not (isinstance(item[key], str) and item[key] or kind == 'variant' and item[key] is None)):
                        raise ValueError('invalid bridge type member')
                    members.append(item['name'])
                unique(members, 'duplicate bridge type member')
            if not isinstance(row['name'], str) or not row['name'].startswith(domain + '.'):
                raise ValueError('invalid bridge type owner')
            names.append(row['name'])
        if names != sorted(names):
            raise ValueError('bridge types must be ordered')
        unique(names, 'duplicate bridge type')
        all_types.extend(names)
    unique(all_codes, 'duplicate bridge opcode')
    unique(all_types, 'duplicate bridge type')
    # 148 is `run workers`, which lowers to a Core operation of its own.
    if sorted(all_codes) != [*range(117, 148), *range(149, 155), *range(158, 400), *range(403, 441), *range(442, 470), 471] or digest(canonical(value)) != BRIDGE_SIGNATURE_SHA256:
        raise ValueError('closed bridge signature contract differs')


def signature_module(value, domain):
    signatures_valid(value)
    if domain not in BRIDGE_CODES:
        raise ValueError('unknown bridge module: ' + str(domain))
    return next(row for row in value['modules'] if row['module'] == domain)


def expected_payload(root):
    """Independently reconstruct generator output from reviewed source identities."""
    compiler_inputs = parse_json(read_input(root, 'stdlib/compiler-sources.json', 256 * 1024))
    fields(compiler_inputs, ('schema', 'compiler', 'catalog'))
    if type(compiler_inputs['schema']) is not int or compiler_inputs['schema'] != 1:
        raise ValueError('invalid compiler source schema')
    identities = {}
    for field, name in (('compiler', 'compiler-sources'), ('catalog', 'core-catalog')):
        paths = compiler_inputs[field]
        if not isinstance(paths, list) or not paths:
            raise ValueError('nonempty compiler source inventory required')
        paths = [relative(path) for path in paths]
        unique(paths, 'duplicate compiler source')
        sources = []
        for path in sorted(paths):
            data = read_input(root, path, 256 * 1024 if path.endswith('.json') else 4 * 1024 * 1024)
            sources.append({'path': path, 'bytes': len(data), 'sha256': digest(data)})
        identities[f'identity/{name}.json'] = canonical({'schema': 1, 'sources': sources})
    unicode_bytes = read_input(root, 'stdlib/unicode/inputs.json', 256 * 1024)
    unicode = parse_json(unicode_bytes)
    fields(unicode, ('version', 'inputs'))
    if unicode['version'] != '16.0.0':
        raise ValueError('Unicode profile differs')
    if not isinstance(unicode['inputs'], list) or not unicode['inputs']:
        raise ValueError('Unicode input identities required')
    for row in unicode['inputs']:
        checked_input(root, row)
    unique([ascii_fold(row['path']) for row in unicode['inputs']], 'duplicate Unicode input')
    if 'stdlib/unicode/LICENSE.txt' not in {row['path'] for row in unicode['inputs']}:
        raise ValueError('Unicode license identity required')
    lock = tomllib.loads(read_input(root, 'Cargo.lock').decode())
    # Design 75 decision 4: every crate whose code decides a bundled result.
    manifest_bytes = read_input(root, 'stdlib/bridge-dependencies.json', 256 * 1024)
    manifest = parse_json(manifest_bytes)
    fields(manifest, ('schema', 'dependencies', 'profiles'))
    if type(manifest['schema']) is not int or manifest['schema'] != 1:
        raise ValueError('invalid bridge dependency schema')
    if manifest['profiles'] != [{'module': 'Rava.Pattern', 'profile': 'rava-pattern-0.1', 'unicode': '16.0.0', 'engines': [{'name': 'regex-automata', 'version': '0.4.18'}, {'name': 'regex-syntax', 'version': '0.8.11'}]}, {'module': 'Rava.Url', 'profile': 'rava-url-0.1', 'unicode': '16.0.0', 'engines': [{'name': 'url', 'version': '2.5.8'}, {'name': 'idna', 'version': '1.1.0'}, {'name': 'idna_adapter', 'version': '1.2.1'}, {'name': 'icu_normalizer', 'version': '2.0.1'}, {'name': 'icu_normalizer_data', 'version': '2.0.0'}, {'name': 'icu_properties', 'version': '2.0.2'}, {'name': 'icu_properties_data', 'version': '2.0.1'}, {'name': 'icu_collections', 'version': '2.0.0'}, {'name': 'icu_provider', 'version': '2.3.1'}, {'name': 'icu_locale_core', 'version': '2.3.0'}, {'name': 'percent-encoding', 'version': '2.3.2'}, {'name': 'form_urlencoded', 'version': '1.2.2'}]}, {'module': 'Rava.Console', 'profile': 'Unicode17Narrow', 'unicode': '17.0.0', 'engines': [{'name': 'unicode-width', 'version': '0.2.2'}]}]:
        raise ValueError('closed bridge profiles differ')
    if not isinstance(manifest['dependencies'], list) or not manifest['dependencies']:
        raise ValueError('bridge dependency identities required')
    for row in manifest['dependencies']:
        fields(row, ('name', 'version', 'url', 'bytes', 'sha256'))
        identity_row(row)
        if not all(isinstance(row[key], str) and row[key] for key in ('name', 'version')):
            raise ValueError('invalid dependency name or version')
        matching = [p for p in lock['package'] if p['name'] == row['name'] and p['version'] == row['version']]
        if len(matching) != 1 or matching[0].get('checksum') != row['sha256']:
            raise ValueError('bridge dependency identity differs: ' + row['name'])
    unique([row['name'] for row in manifest['dependencies']], 'duplicate bridge dependency')
    signatures = read_input(root, 'stdlib/bridge-signatures.json', 256 * 1024)
    signature_value = parse_json(signatures)
    signatures_valid(signature_value)
    source_list = parse_json(read_input(root, 'stdlib/bridge-sources.json', 256 * 1024))
    fields(source_list, ('schema', 'sources'))
    if type(source_list['schema']) is not int or source_list['schema'] != 1 or not isinstance(source_list['sources'], list) or not source_list['sources']:
        raise ValueError('invalid bridge source schema')
    source_paths = [relative(path) for path in source_list['sources']]
    unique([ascii_fold(path) for path in source_paths], 'duplicate bridge source')
    sources = []
    for path in sorted(source_paths):
        data = read_input(root, path)
        sources.append({'path': path, 'bytes': len(data), 'sha256': digest(data)})
    bridge = canonical({'bridge_schema': 2, 'signature_table': signature_value,
                        'unicode_data_manifest_digest': digest(unicode_bytes),
                        'dependencies': sorted(manifest['dependencies'], key=lambda p: (p['name'], p['version'])),
                        'profiles': manifest['profiles'],
                        'sources': sources})
    payload = {**identities, 'unicode/inputs.json': unicode_bytes, 'bridge-dependencies.json': manifest_bytes,
               'unicode/LICENSE.txt': read_input(root, 'stdlib/unicode/LICENSE.txt'),
               'bridge-signatures.json': signatures, 'bridge.json': bridge}
    module_inputs = parse_json(read_input(root, 'stdlib/modules.json', 256 * 1024))
    fields(module_inputs, ('schema', 'modules'))
    if type(module_inputs['schema']) is not int or module_inputs['schema'] != 1 or not isinstance(module_inputs['modules'], list) or not 0 < len(module_inputs['modules']) <= 64:
        raise ValueError('invalid module schema or count')
    modules = []
    domains, paths, total = set(), set(), 0
    for row in module_inputs['modules']:
        fields(row, ('domain', 'path', 'dependencies'))
        if not isinstance(row['domain'], str) or not re.fullmatch(r'Rava(?:\.[A-Z][A-Za-z0-9_]*)+', row['domain']):
            raise ValueError('invalid standard domain')
        path = relative(row['path'])
        if not path.endswith('.rava') or not isinstance(row['dependencies'], list) or not all(isinstance(p, str) for p in row['dependencies']):
            raise ValueError('invalid module path or dependencies')
        if ascii_fold(row['domain']) in domains or ascii_fold(path) in paths:
            raise ValueError('colliding standard domain or module path')
        domains.add(ascii_fold(row['domain']))
        paths.add(ascii_fold(path))
        unique(row['dependencies'], 'duplicate standard dependency')
        data = read_input(root, 'stdlib/' + path)
        total += len(data)
        if total > 4 * 1024 * 1024:
            raise ValueError('standard source total exceeds size limit')
        payload[path] = data
        modules.append({**row, 'dependencies': sorted(row['dependencies']), 'bytes': len(data), 'sha256': digest(data)})
    unique([ascii_fold(row['domain']) for row in modules], 'colliding standard domains')
    unique([ascii_fold(row['path']) for row in modules], 'duplicate module path')
    domains = {row['domain'] for row in modules}
    if any(set(row['dependencies']) - domains for row in modules):
        raise ValueError('unknown standard dependency')
    if sum(row['bytes'] for row in modules) > 4 * 1024 * 1024:
        raise ValueError('standard source total exceeds size limit')
    version = tomllib.loads(read_input(root, 'Cargo.toml').decode())['workspace']['package']['version']
    payload['catalog.json'] = canonical({'catalog_schema': 1, 'toolchain_version': version,
                                        'language_profile': '0.1/M06-04-tasks', 'unicode_profile': '16.0.0',
                                        'unicode_data_manifest_digest': digest(unicode_bytes),
                                        'bridge_digest': digest(bridge),
                                        'modules': sorted(modules, key=lambda m: m['domain'])})
    if len(payload['catalog.json']) > 256 * 1024:
        raise ValueError('standard catalog exceeds size limit')
    return payload


def invoke(command, cwd, env, *, success=True, expected=None, diagnostic=None):
    command = [str(arg) for arg in command]
    scope = ProcessScope()
    previous = {}
    with tempfile.TemporaryDirectory(prefix='rava stdlib command ') as temporary:
        log = Path(temporary) / 'output.log'
        try:
            for number in (signal.SIGINT, signal.SIGTERM):
                previous[number] = signal.signal(number, lambda _number, _frame: scope.cancel())
            code, interrupted = execute_process(command, log, cwd, env, 60, scope)
        finally:
            for number, handler in previous.items():
                signal.signal(number, handler)
        output = log.read_bytes()
    if interrupted:
        raise TimeoutError(f'command interrupted or exceeded 60 seconds: {command}\n{output[-4000:].decode(errors="replace")}')
    # Signals are infrastructure failures, never successful negative evidence.
    if code < 0 or (code == 0) != success:
        raise ValueError(f'command status differs ({code}): {command}\n{output.decode(errors="replace")}')
    if expected is not None and output != expected:
        raise ValueError(f'command output differs: {command}: {output!r}')
    if diagnostic is not None:
        # The settlement helper captures one ordered stdout/stderr log. CLI JSON
        # failures are emitted on stderr, which remains present in that log.
        data = json.loads(output)
        if not any(row['code'] == diagnostic for row in data.get('diagnostics', [])):
            raise ValueError(f'missing {diagnostic}: {output!r}')
    return output


def load_operation_matrix(matrix_path, signatures_path):
    matrix = parse_json(matrix_path.read_bytes())
    signatures = parse_json(signatures_path.read_bytes())
    string_signatures = signature_module(signatures, 'Rava.String')
    fields(matrix, ('schema', 'cases'))
    rows = matrix['cases']
    if type(matrix['schema']) is not int or matrix['schema'] != 1 or not isinstance(rows, list) or not rows:
        raise ValueError('invalid String operation matrix')
    for row in rows:
        fields(row, ('name', 'operation', 'kind', 'source', 'output'))
        if (not all(isinstance(value, str) and value for value in row.values())
                or row['kind'] not in ('success', 'empty', 'empty_range', 'absence', 'failure')):
            raise ValueError('invalid String operation case')
    unique([row['name'] for row in rows], 'duplicate String operation case')
    operations = {row['name'] for row in string_signatures['operations']}
    if ({row['operation'] for row in rows} != operations
            or {row['operation'] for row in rows if row['kind'] == 'empty'} != operations
            or {row['operation'] for row in rows if row['kind'] == 'success'} != operations):
        raise ValueError('String operation matrix must cover all operations, success and empty inputs')
    return rows


def operation_matrix(root):
    return load_operation_matrix(root / 'crates/rava-compiler/tests/fixtures/standard-string.json',
                                 root / 'stdlib/bridge-signatures.json')


def list_composition(root):
    case = parse_json((root / 'crates/rava-compiler/tests/fixtures/standard-list.json').read_bytes())
    fields(case, ('schema', 'operations', 'source', 'output', 'cases'))
    module = (root / 'stdlib/Rava/List.rava').read_text()
    operations = set(re.findall(r'^public def (.*?)(?: with any |\()', module, re.M))
    if (case['schema'] != 1 or not isinstance(case['operations'], list)
            or set(case['operations']) != operations
            or len(case['operations']) != len(operations)
            or not all(isinstance(case[k], str) and case[k] for k in ('source', 'output'))):
        raise ValueError('List composition must cover every public operation')
    rows = case['cases']
    if not isinstance(rows, list) or not rows:
        raise ValueError('List composition needs executable cases')
    unique([r['name'] for r in rows], 'duplicate List case')
    if {r['operation'] for r in rows} != operations:
        raise ValueError('List cases must cover every public operation')
    for row in rows:
        fields(row, ('name', 'operation', 'result_type', 'expression', 'output'))
        definition = f"def {row['name']}() ret {row['result_type']} =\n  return {row['expression']}\n"
        if (definition not in case['source']
                or f"call {row['name']}()" not in case['source'].split('def main()')[-1]
                or f"call Lists.{row['operation']}(" not in row['expression']):
            raise ValueError('List coverage differs from executable cases')
    expected = 'Results { ' + ', '.join(f"c{i}: {row['output']}" for i, row in enumerate(rows)) + ' }\n'
    if expected != case['output']:
        raise ValueError('List case expectations differ from composition output')
    return case


def numeric_composition(root):
    case = parse_json((root / 'crates/rava-compiler/tests/fixtures/standard-mathematics.json').read_bytes())
    fields(case, ('schema', 'source', 'output', 'cases'))
    expected = {(alias, name) for module, alias in [('Mathematics', 'Math'), ('Statistics', 'Stats')]
                for name in re.findall(r'^public def (.*?)\(', (root / f'stdlib/Rava/{module}.rava').read_text(), re.M)}
    rows = case['cases']
    if case['schema'] != 1 or {(r['module'], r['operation']) for r in rows} != expected:
        raise ValueError('numeric composition must cover every public operation')
    unique([r['name'] for r in rows], 'duplicate numeric case')
    for row in rows:
        fields(row, ('name', 'module', 'operation', 'expression'))
        definition = f"def {row['name']}() ret Bool =\n  return {row['expression']}\n"
        if (definition not in case['source'] or f"call {row['name']}()" not in case['source'].split('def main()')[-1]
                or f"call {row['module']}.{row['operation']}(" not in row['expression']):
            raise ValueError('numeric coverage differs from executable cases')
    if case['output'] != '[' + ', '.join('true' for _ in rows) + ']\n':
        raise ValueError('numeric expectations differ from composition output')
    return case



def binary_composition(root):
    case = parse_json((root / 'crates/rava-compiler/tests/fixtures/standard-binary.json').read_bytes())
    fields(case, ('schema', 'source', 'output', 'cases'))
    expected = set(re.findall(r'^public def (.*?)\(', (root / 'stdlib/Rava/Binary.rava').read_text(), re.M))
    rows = case['cases']
    if case['schema'] != 1 or {r['operation'] for r in rows} != expected:
        raise ValueError('binary composition must cover every public operation')
    unique([r['name'] for r in rows], 'duplicate binary case')
    for row in rows:
        fields(row, ('name', 'operation', 'expression'))
        definition = f"def {row['name']}() ret Bool =\n  return {row['expression']}\n"
        if (definition not in case['source'] or f"call {row['name']}()" not in case['source'].split('def main()')[-1]
                or f"call Binary.{row['operation']}(" not in row['expression']):
            raise ValueError('binary coverage differs from executable cases')
    if case['output'] != '[' + ', '.join('true' for _ in rows) + ']\n':
        raise ValueError('binary expectations differ from composition output')
    return case

def pattern_composition(root):
    case = parse_json((root / 'crates/rava-compiler/tests/fixtures/standard-pattern.json').read_bytes())
    fields(case, ('schema', 'source', 'output', 'cases'))
    expected = set(re.findall(r'^public def (.*?)\(', (root / 'stdlib/Rava/Pattern.rava').read_text(), re.M))
    rows = case['cases']
    if case['schema'] != 1 or {r['operation'] for r in rows} != expected:
        raise ValueError('pattern composition must cover every public operation')
    unique([r['name'] for r in rows], 'duplicate pattern case')
    for row in rows:
        fields(row, ('name', 'operation', 'body'))
        body = '\n'.join('  ' + line for line in row['body'].splitlines())
        definition = f"def {row['name']}() ret Bool =\n{body}\n"
        if (definition not in case['source'] or f"call {row['name']}()" not in case['source'].split('def main()')[-1]
                or f"call Patterns.{row['operation']}(" not in row['body']):
            raise ValueError('pattern coverage differs from executable cases')
    if case['output'] != '[' + ', '.join('true' for _ in rows) + ']\n':
        raise ValueError('pattern expectations differ from composition output')
    return case


def protocol_composition(root):
    case = parse_json((root / 'crates/rava-compiler/tests/fixtures/standard-protocols.json').read_bytes())
    fields(case, ('schema', 'source', 'output', 'cases'))
    expected = {name for module in ('Url', 'Http') for name in re.findall(r'^public def (.*?)\(', (root / f'stdlib/Rava/{module}.rava').read_text(), re.M)}
    rows = case['cases']
    if case['schema'] != 1 or {r['operation'] for r in rows} != expected:
        raise ValueError('protocol composition must cover every public operation')
    unique([r['name'] for r in rows], 'duplicate protocol case')
    for row in rows:
        fields(row, ('name', 'operation', 'body'))
        body = '\n'.join('  ' + line for line in row['body'].splitlines())
        definition = f"def {row['name']}() ret Bool =\n{body}\n"
        if (definition not in case['source'] or f"call {row['name']}()" not in case['source'].split('def main()')[-1]
                or not any(f"call {alias}.{row['operation']}(" in row['body'] for alias in ("Urls", "Http"))):
            raise ValueError('protocol coverage differs from executable cases')
    if case['output'] != '[' + ', '.join('true' for _ in rows) + ']\n':
        raise ValueError('protocol expectations differ from composition output')
    return case


def csv_composition(root):
    raw = (root / 'crates/rava-compiler/tests/fixtures/standard-csv.json').read_bytes()
    if digest(raw) != 'fa0af4379ae4396e1bea199a54cf4efc280dc5b7884be482091a0a4bd6f34bd3':
        raise ValueError('CSV independent corpus identity differs')
    case = parse_json(raw)
    if case['profile'] != 'rava-csv-0.1' or len(case['labels']) != 84:
        raise ValueError('CSV profile or executable coverage differs')
    expected = set(re.findall(r'^public def (.*?)\(', (root / 'stdlib/Rava/Csv.rava').read_text(), re.M))
    if expected != {'parse csv', 'render csv', 'csv codec'} or any(f'call Csv.{name}(' not in case['source'] for name in expected):
        raise ValueError('CSV composition must cover every public operation')
    return case

def toml_composition(root):
    raw = (root / 'crates/rava-compiler/tests/fixtures/standard-toml.json').read_bytes()
    if digest(raw) != 'aba1f14563bd32d1bf006c0a1a66c6377304c0eef3ff5d64338cef209648c33a':
        raise ValueError('TOML independent corpus identity differs')
    case = parse_json(raw)
    if case['profile'] != 'rava-toml-1.0' or len(case['labels']) != 88:
        raise ValueError('TOML profile or executable coverage differs')
    expected = set(re.findall(r'^public def (.*?)\(', (root / 'stdlib/Rava/Toml.rava').read_text(), re.M))
    if expected != {'parse toml', 'render toml', 'toml codec'} or any(f'call Tomls.{name}(' not in case['source'] for name in expected):
        raise ValueError('TOML composition must cover every public operation')
    return case


def files_composition(root):
    raw = (root / 'crates/rava-compiler/tests/fixtures/standard-files.json').read_bytes()
    host = (root / 'crates/rava-compiler/tests/fixtures/standard-files-host.rava').read_bytes()
    if digest(raw) != '9d8a14080638ebf685de02b1ba0c7a6a075f4f81fefcf1dbb143a65c0770318c' or digest(host) != '3596a07571abff7a2f6ff52471f43946c100a8554b0dc43255173705035d66ef':
        raise ValueError('Files composition identity differs')
    case = parse_json(raw)
    if case['profile'] != 'rava-files-0.0.2' or len(case['labels']) != 23:
        raise ValueError('Files profile or executable coverage differs')
    expected = set(re.findall(r'^public def (.*?)\(', (root / 'stdlib/Rava/Files.rava').read_text(), re.M))
    if len(expected) != 35 or any(f'call Files.{name}(' not in case['source'] + host.decode() for name in expected):
        raise ValueError('Files composition must cover every public operation')
    return case, host.decode()

def console_composition(root):
    raw = (root / 'crates/rava-compiler/tests/fixtures/standard-console.json').read_bytes()
    host = (root / 'crates/rava-compiler/tests/fixtures/standard-console-host.rava').read_bytes()
    if digest(raw) != '5bd41cec05f359096a07969e663acdbef8a88da5b5cde13600090111f6225bd0' or digest(host) != '6a410e51906afc3982c0ce5b504a598ce34f3ed0eabc2407be38654f08d428ef':
        raise ValueError('Console composition identity differs')
    case = parse_json(raw)
    expected = set(re.findall(r'^public def (.*?)\(', (root / 'stdlib/Rava/Console.rava').read_text(), re.M))
    if len(expected) != 20 or any(f'call Terminal.{name}(' not in case['source'] + host.decode() for name in expected):
        raise ValueError('Console composition must cover every public operation')
    return case, host.decode()

def time_composition(root):
    raw = (root / 'crates/rava-compiler/tests/fixtures/standard-time.json').read_bytes()
    host = (root / 'crates/rava-compiler/tests/fixtures/standard-time-host.rava').read_bytes()
    if digest(raw) != '559633cf3ba5867b30ae6472e905a2252d27f9ebe6c18214e14f9aaf5a077ef4' or digest(host) != '66c03e8b213f70af9ad4e7ed195879a896ecbdd43d7de527a1e2aa2547f7d719':
        raise ValueError('Time composition identity differs')
    case = parse_json(raw)
    expected = set(re.findall(r'^public def (.*?)\(', (root / 'stdlib/Rava/Time.rava').read_text(), re.M))
    if len(expected) != 24 or any(f'call Times.{name}(' not in case['source'] + host.decode() for name in expected):
        raise ValueError('Time composition must cover every public operation')
    return case, host.decode()

def verify_operations(rows, compiler, work, call, *, native, settle=None):
    """Use the same executable examples for development and extracted releases. Each native
    program is returned for a later run, or handed to `settle` once it has run."""
    binaries = []
    for index, row in enumerate(rows):
        source = work / f'string-case-{index}.rava'
        source.write_text(row['source'])
        expected = row['output'].encode()
        call([compiler, 'reference', source], expected=expected)
        if native:
            executable = work / f'string-case-{index}'
            call([compiler, 'build', source, '-o', executable, '--json'])
            call([executable], expected=expected)
        source.unlink()
        if native:
            if settle is None:
                binaries.append((executable, expected))
            else:
                settle(executable, expected)
    return rows, binaries


def verify(root, payload_tool, compiler, runtime=None):
    expected = expected_payload(root)
    env = {key: value for key, value in os.environ.items() if not key.startswith('RAVA_')}
    if 'RAVA_CLANG' in os.environ:
        env['RAVA_CLANG'] = os.environ['RAVA_CLANG']
    if runtime:
        env['RAVA_RUNTIME_LIB'] = str(runtime)
    checks = 0
    with tempfile.TemporaryDirectory(prefix='rava standard library ') as temporary:
        work = Path(temporary)
        library = work / 'library'
        def call(command, **kwargs):
            nonlocal checks
            output = invoke(command, work, env, **kwargs)
            checks += 1
            return output
        identity = json.loads(call([payload_tool, '--json']))
        if (identity['bundle_digest'] != digest(expected['catalog.json'])
                or identity['bridge_digest'] != digest(expected['bridge.json'])):
            raise ValueError('compiled library identity differs from current source')
        call([payload_tool, '--write', library])
        if {p.relative_to(library).as_posix(): p.read_bytes() for p in library.rglob('*') if p.is_file()} != expected:
            raise ValueError('delivered payload differs from source')
        call([payload_tool, '--check', library])
        call([payload_tool, '--write', library], success=False)
        env['RAVA_STANDARD_LIBRARY'] = str(library)
        def without_library(binary, expected_output):
            """Rerun a native program while the standard library is moved away, then delete it,
            so the check holds one program at a time (about 72 MB each with the debug runtime)."""
            current = Path(env['RAVA_STANDARD_LIBRARY'])
            aside = current.with_name(current.name + ' moved aside')
            current.rename(aside)
            try:
                call([binary], expected=expected_output)
            finally:
                aside.rename(current)
            binary.unlink()
        rows, _ = verify_operations(operation_matrix(root), compiler, work, call, native=runtime is not None,
                                    settle=without_library)
        composition = list_composition(root)
        list_source = work / 'list-composition.rava'
        list_source.write_text(composition['source'])
        list_output = composition['output'].encode()
        call([compiler, 'reference', list_source], expected=list_output)
        if runtime:
            list_binary = work / 'list-composition'
            call([compiler, 'build', list_source, '-o', list_binary, '--json'])
            call([list_binary], expected=list_output)
            without_library(list_binary, list_output)
        list_source.unlink()
        numeric = numeric_composition(root)
        numeric_source = work / 'numeric-composition.rava'
        numeric_source.write_text(numeric['source'])
        numeric_output = numeric['output'].encode()
        call([compiler, 'reference', numeric_source], expected=numeric_output)
        if runtime:
            numeric_binary = work / 'numeric-composition'
            call([compiler, 'build', numeric_source, '-o', numeric_binary, '--json'])
            call([numeric_binary], expected=numeric_output)
            without_library(numeric_binary, numeric_output)
        numeric_source.unlink()
        binary = binary_composition(root)
        binary_source = work / 'binary-composition.rava'
        binary_source.write_text(binary['source'])
        binary_output = binary['output'].encode()
        call([compiler, 'reference', binary_source], expected=binary_output)
        if runtime:
            binary_program = work / 'binary-composition'
            call([compiler, 'build', binary_source, '-o', binary_program, '--json'])
            call([binary_program], expected=binary_output)
            without_library(binary_program, binary_output)
        binary_source.unlink()
        pattern = pattern_composition(root)
        pattern_source = work / 'pattern-composition.rava'
        pattern_source.write_text(pattern['source'])
        pattern_output = pattern['output'].encode()
        call([compiler, 'reference', pattern_source], expected=pattern_output)
        if runtime:
            pattern_program = work / 'pattern-composition'
            call([compiler, 'build', pattern_source, '-o', pattern_program, '--json'])
            call([pattern_program], expected=pattern_output)
            without_library(pattern_program, pattern_output)
        pattern_source.unlink()
        protocol = protocol_composition(root)
        protocol_source = work / 'protocol-composition.rava'
        protocol_source.write_text(protocol['source'])
        protocol_output = protocol['output'].encode()
        call([compiler, 'reference', protocol_source], expected=protocol_output)
        if runtime:
            protocol_program = work / 'protocol-composition'
            call([compiler, 'build', protocol_source, '-o', protocol_program, '--json'])
            call([protocol_program], expected=protocol_output)
            without_library(protocol_program, protocol_output)
        protocol_source.unlink()
        csv = csv_composition(root)
        csv_source = work / 'csv-composition.rava'
        csv_source.write_text(csv['source'])
        csv_output = csv['output'].encode()
        call([compiler, 'reference', csv_source], expected=csv_output)
        if runtime:
            csv_program = work / 'csv-composition'
            call([compiler, 'build', csv_source, '-o', csv_program, '--json'])
            call([csv_program], expected=csv_output)
            without_library(csv_program, csv_output)
        csv_source.unlink()
        toml = toml_composition(root)
        toml_source = work / 'toml-composition.rava'
        toml_source.write_text(toml['source'])
        toml_output = toml['output'].encode()
        call([compiler, 'reference', toml_source], expected=toml_output)
        if runtime:
            toml_program = work / 'toml-composition'
            call([compiler, 'build', toml_source, '-o', toml_program, '--json'])
            call([toml_program], expected=toml_output)
            without_library(toml_program, toml_output)
        toml_source.unlink()
        def language_0_0_2(name, domain, modules, source):
            """A manifest for a program of modules built on Rava.IO, which need 0.0.2 (Design 129)."""
            manifest = work / (name + '.toml')
            manifest.write_text('[project]\nname="' + name + '"\nlanguage="0.0.2"\nunicode="16.0.0"\n'
                                'markdown="commonmark-0.31.2-safe"\n[grants]\n[standard]\nmodules=' + json.dumps(modules) +
                                '\n[modules]\n' + domain + '="' + source.name + '"\n')
            return ['--manifest', manifest]
        console, console_host_text = console_composition(root)
        console_source = work / 'console-values.rava'
        console_source.write_text(console['source'])
        console_output = console['output'].encode()
        console_values = language_0_0_2('console-values', 'ConsoleValues', ['Rava.Console', 'Rava.String'], console_source)
        call([compiler, 'reference', *console_values], expected=console_output)
        if runtime:
            console_program = work / 'console-values'
            call([compiler, 'build', *console_values, '-o', console_program, '--json'])
            without_library(console_program, console_output)
        console_source.unlink()
        console_host_source = work / 'console-host.rava'
        console_host_source.write_text(console_host_text)
        console_manifest = work / 'console-host.toml'
        console_manifest.write_text('[project]\nname="console-check"\nlanguage="0.0.2"\nunicode="16.0.0"\nmarkdown="commonmark-0.31.2-safe"\n'
                                    '[standard]\nmodules=["Rava.Console","Rava.IO"]\n[modules]\nConsoleHost="console-host.rava"\n'
                                    '[grants.terminal]\nkind="console"\nmaximum_bytes=64\n')
        console_arguments = ['--manifest', console_manifest, '--grant', 'using=terminal']
        console_input = work / 'console-input.bin'
        console_input.write_bytes(bytes([0, 255, 65, 10]))
        console_launcher = work / 'console-launcher.py'
        console_launcher.write_text('import os, sys\n'
                                    'for fd, (path, mode) in enumerate(zip(sys.argv[1:4], ("rb", "xb", "xb"))):\n'
                                    '    with open(path, mode) as stream: os.dup2(stream.fileno(), fd)\n'
                                    'os.execv(sys.argv[4], sys.argv[4:])\n')
        def raw_console(command, label):
            nonlocal checks
            out = work / (label + '.stdout')
            err = work / (label + '.stderr')
            call([sys.executable, '-I', console_launcher, console_input, out, err, *command], expected=b'')
            if out.read_bytes() != console_input.read_bytes() or err.read_bytes() != console_input.read_bytes():
                raise ValueError('Console raw stream result differs: ' + label)
            checks += 2
        raw_console([compiler, 'reference', *console_arguments], 'console-reference')
        if runtime:
            console_host_program = work / 'console-host'
            call([compiler, 'build', '--manifest', console_manifest, '-o', console_host_program, '--json'])
        console_host_source.unlink()
        time_case, time_host_text = time_composition(root)
        time_source = work / 'time-values.rava'
        time_source.write_text(time_case['source'])
        time_output = time_case['output'].encode()
        time_values = language_0_0_2('time-values', 'TimeValues', ['Rava.Time', 'Rava.String'], time_source)
        call([compiler, 'reference', *time_values], expected=time_output)
        if runtime:
            time_program = work / 'time-values'
            call([compiler, 'build', *time_values, '-o', time_program, '--json'])
            without_library(time_program, time_output)
        time_source.unlink()
        time_host_source = work / 'time-host.rava'
        time_host_source.write_text(time_host_text)
        time_manifest = work / 'time-host.toml'
        time_manifest.write_text('[project]\nname="time-check"\nlanguage="0.0.2"\nunicode="16.0.0"\nmarkdown="commonmark-0.31.2-safe"\n'
                                 '[standard]\nmodules=["Rava.Time","Rava.IO"]\n[modules]\nTimeHost="time-host.rava"\n'
                                 '[grants.clock]\nkind="clock"\n')
        time_arguments = ['--manifest', time_manifest, '--grant', 'using=clock']
        call([compiler, 'reference', *time_arguments], expected=b'true\n')
        if runtime:
            time_host_program = work / 'time-host'
            call([compiler, 'build', '--manifest', time_manifest, '-o', time_host_program, '--json'])
        time_host_source.unlink()
        files, host_text = files_composition(root)
        files_source = work / 'files-values.rava'
        files_source.write_text(files['source'])
        files_output = files['output'].encode()
        files_values = language_0_0_2('files-values', 'FilesValues', ['Rava.Files'], files_source)
        call([compiler, 'reference', *files_values], expected=files_output)
        if runtime:
            files_program = work / 'files-values'
            call([compiler, 'build', *files_values, '-o', files_program, '--json'])
            without_library(files_program, files_output)
        files_source.unlink()
        files_root = work / 'files-root'
        files_root.mkdir()
        host_source = work / 'files-host.rava'
        host_source.write_text(host_text)
        host_manifest = work / 'files-host.toml'
        host_manifest.write_text('[project]\nname="files-check"\nlanguage="0.0.2"\nunicode="16.0.0"\nmarkdown="commonmark-0.31.2-safe"\n'
                                 '[standard]\nmodules=["Rava.Files","Rava.IO"]\n'
                                 '[modules]\n"FilesHost"="files-host.rava"\n'
                                 '[grants.reads]\nkind="file-read"\nroot=' + json.dumps(str(files_root)) + '\nmaximum_bytes=64\nmaximum_entries=1024\n'
                                 '[grants.writes]\nkind="file-write"\nroot=' + json.dumps(str(files_root)) + '\nmaximum_bytes=64\nmaximum_entries=1024\nremove=true\npersistence="written"\n')
        host_arguments = ['--manifest', host_manifest, '--grant', 'reading=reads', '--grant', 'using=writes']
        call([compiler, 'reference', *host_arguments], expected=b'true\n')
        if list(files_root.iterdir()):
            raise ValueError('Files reference composition left entries behind')
        if runtime:
            files_host_program = work / 'files-host'
            call([compiler, 'build', '--manifest', host_manifest, '-o', files_host_program, '--json'])
        host_source.unlink()
        source = work / 'program.rava'
        source.write_text(SMOKE)
        call([compiler, 'check', source, '--json'])
        call([compiler, 'reference', source], expected=b'1\n')
        for path in ['catalog.json', 'Rava/String.rava', 'bridge.json', 'bridge-signatures.json', 'bridge-dependencies.json', 'unicode/inputs.json', 'unicode/LICENSE.txt']:
            target = library / path
            saved = target.read_bytes()
            target.write_bytes(saved + b' ')
            call([payload_tool, '--check', library], success=False)
            if path in ('catalog.json', 'Rava/String.rava'):
                call([compiler, 'check', source, '--json'], success=False, diagnostic='E_STANDARD_LIBRARY')
            target.write_bytes(saved)
        target = library / 'Rava/String.rava'
        saved = target.read_bytes()
        external = work / 'source-copy.rava'
        external.write_bytes(saved)
        target.unlink()
        target.symlink_to(external)
        call([compiler, 'check', source, '--json'], success=False, diagnostic='E_STANDARD_LIBRARY')
        target.unlink()
        target.write_bytes(saved)
        directory = library / 'Rava'
        external_directory = work / 'source-directory'
        directory.rename(external_directory)
        directory.symlink_to(external_directory, target_is_directory=True)
        call([compiler, 'check', source, '--json'], success=False, diagnostic='E_STANDARD_LIBRARY')
        directory.unlink()
        external_directory.rename(directory)
        call([compiler, 'format', target, '--json'], success=False, diagnostic='E_IO')
        if target.read_bytes() != saved:
            raise ValueError('formatter changed installed standard source')
        source.write_text('def main() ret Nat =\n  return call _rava_string_grapheme_count(of: "x")\n')
        call([compiler, 'check', source, '--json'], success=False)
        # A copied wrapper has Project origin and cannot use the private bridge.
        call([compiler, 'check', external, '--json'], success=False)
        source.write_text(SMOKE)
        relocated = work / 'relocated library'
        library.rename(relocated)
        call([compiler, 'check', source, '--json'], success=False, diagnostic='E_STANDARD_LIBRARY')
        env['RAVA_STANDARD_LIBRARY'] = str(relocated)
        call([compiler, 'reference', source], expected=b'1\n')
        if runtime:
            executable = work / 'program'
            call([compiler, 'build', source, '-o', executable, '--json'])
            source.unlink()
            shutil.rmtree(relocated)
            call([executable], expected=b'1\n')
            raw_console([console_host_program, *console_arguments], 'console-native-without-payload')
            call([time_host_program, *time_arguments], expected=b'true\n')
            call([files_host_program, *host_arguments], expected=b'true\n')
            if list(files_root.iterdir()):
                raise ValueError('Files native composition left entries behind')
        return {'status': 'passed', 'checks': checks, 'payload_files': len(expected),
                'list_operations': len(composition['operations']),
                'operation_cases': len(rows), 'operations': len({row['operation'] for row in rows}),
                'engines': ['reference', 'native'] if runtime else ['reference'],
                'bundle_digest': identity['bundle_digest'], 'bridge_digest': identity['bridge_digest']}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--workspace', type=Path, default=ROOT)
    parser.add_argument('--payload-tool', type=Path, required=True)
    parser.add_argument('--compiler', type=Path, required=True)
    parser.add_argument('--runtime', type=Path)
    parser.add_argument('--report', type=Path)
    arguments = parser.parse_args(argv)
    try:
        result = verify(arguments.workspace.resolve(), arguments.payload_tool.resolve(),
                        arguments.compiler.resolve(), arguments.runtime.resolve() if arguments.runtime else None)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        result = {'status': 'failed', 'error': str(error)}
        if arguments.report:
            arguments.report.parent.mkdir(parents=True, exist_ok=True)
            arguments.report.write_text(json.dumps(result, indent=2) + '\n')
        print(json.dumps(result))
        return 1
    if arguments.report:
        arguments.report.parent.mkdir(parents=True, exist_ok=True)
        arguments.report.write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps(result, sort_keys=True))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
