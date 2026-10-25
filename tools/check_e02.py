"""Run the agreed E02 application, canonical tests and public operation examples."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import sys
import tempfile

if sys.version_info < (3, 11):
    raise SystemExit('Rava verification and release tools require Python 3.11 or newer')
import tomllib
from check_stdlib import canonical, digest, fields, parse_json, read_input, unique
from process_measurement import ProcessFailure, run_process

ROOT = Path(__file__).resolve().parent.parent
SCOPE = ['E02-16', 'E02-17', 'E02-20-command-composition']
SOURCE_PATHS = ('rava.toml', 'app.rava', 'configuration.rava', 'checks.rava', 'cases.json')
STANDARD = ('Rava.Arguments', 'Rava.Codec', 'Rava.Failure', 'Rava.Json', 'Rava.String')
# Json's exact integer accessor uses Mathematics; the manifest still admits STANDARD.
STANDARD_CLOSURE = STANDARD + ('Rava.Mathematics',)
# Installed after E02; the E02 application still selects exactly STANDARD.
LATER = ('Rava.Binary', 'Rava.Bytes', 'Rava.Console', 'Rava.Csv', 'Rava.Database', 'Rava.Decisions',
         'Rava.Environment', 'Rava.Files',
         'Rava.Http', 'Rava.HttpClient', 'Rava.HttpServer', 'Rava.IO', 'Rava.List', 'Rava.Mathematics', 'Rava.Pattern', 'Rava.Random',
         'Rava.Security', 'Rava.Statistics', 'Rava.Summary', 'Rava.Text', 'Rava.Time', 'Rava.Toml', 'Rava.Url', 'Rava.Work')
OPERATIONS = {
    'Rava.Arguments': ('arguments', 'argument bytes', 'argument strings', 'render issue'),
    'Rava.Codec': ('decode value', 'encode value', 'compose codecs', 'constrain codec',
                   'validate representation', 'record fields', 'required field', 'decode string',
                   'decode boolean', 'decode number', 'decode integer', 'decode natural',
                   'at codec field', 'at codec element', 'check tree limits'),
    'Rava.Json': ('json tree', 'make json', 'node at', 'string at', 'number at', 'integer at', 'boolean at'),
    'Rava.String': ('utf8 byte count', 'scalar count', 'grapheme count', 'scalar at',
                    'grapheme at', 'slice scalars', 'slice graphemes', 'scalars', 'graphemes',
                    'word segments', 'words', 'find substring', 'normalize string',
                    'uppercase string', 'lowercase string', 'fold string case',
                    # Design 72's text operations.
                    'split string', 'split string once', 'split lines', 'trim whitespace',
                    'trim leading whitespace', 'trim trailing whitespace', 'remove prefix',
                    'remove suffix', 'has prefix', 'has suffix', 'contains substring',
                    'replace all', 'replace first', 'join strings', 'repeat string', 'pad start',
                    'pad end', 'reverse graphemes', 'equal ignoring case', 'find ignoring case',
                    'checked split string', 'checked replace all',
                    # Design 72's number spellings.
                    'parse integer', 'parse natural', 'parse number', 'render integer',
                    'render natural', 'render fraction', 'render decimal',
                    # The readable list form.
                    'render strings'),
}
# Dependency documentation retains its declared check-only example mode.
DEPENDENCY_OPERATIONS = {
    'Rava.Mathematics': ('natural difference', 'absolute integer', 'integer sign',
                        'absolute number', 'number sign', 'whole number', 'round to multiple',
                        'natural sum', 'natural product', 'divide integers',
                        'greatest common divisor', 'least common multiple', 'integer power',
                        'integer square root', 'denominator', 'numerator', 'number power',
                        'round to integer', 'approximate subtract', 'approximate multiply',
                        'approximate divide', 'approximate negate', 'approximate absolute',
                        'approximate compare', 'exact number', 'approximate square root',
                        'approximate cube root', 'approximate exponential',
                        'approximate natural logarithm', 'approximate binary logarithm',
                        'approximate decimal logarithm', 'approximate power', 'approximate sine',
                        'approximate cosine', 'approximate tangent', 'approximate arc sine',
                        'approximate arc cosine', 'approximate arc tangent',
                        'approximate arc tangent of ratio', 'approximate hypotenuse',
                        'approximate pi', 'approximate euler number'),
}

APPLICATION = ('success', 'invalid-argument-encoding', 'malformed-json', 'missing-field',
               'unknown-field', 'wrong-kind-field', 'domain-validation', 'argument-count')
SECTIONS = ('meaning', 'origin', 'absence', 'failure', 'faults', 'authority', 'lifecycle',
            'cancellation', 'cost', 'interoperability', 'compatibility', 'verification')
ENGINES = ('reference', 'native')
# Existing complete test-report transport: 256 bounded64KiB states +16MiB metadata.
COMMAND_LOG_LIMIT = 32 * 1024 * 1024
STARTER = ('domain Application\n\ndef main() ret Int =\n  let scores be [10, 20, 30]\n'
           '  let total be from scores as score\n    keep those where score > 10\n'
           '    then calculate sum of score\n  return total\n')


def starter_sources():
    manifest = ('[project]\nname = "E02 starter"\nlanguage = "0.0.3"\nunicode = "16.0.0"\n'
                'markdown = "commonmark-0.31.2-safe"\n\n[grants]\n\n[modules]\n'
                'Application = "application.rava"\n')
    return {'application.rava': STARTER.encode(), 'rava.toml': manifest.encode()}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def is_digest(value):
    return isinstance(value, str) and re.fullmatch('[0-9a-f]{64}', value) is not None


def artifact(path):
    hasher = hashlib.sha256()
    size = 0
    with Path(path).open('rb') as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b''):
            size += len(block)
            hasher.update(block)
    return {'bytes': size, 'sha256': hasher.hexdigest()}


def load_fixture(root):
    sources = {path: read_input(root, path) for path in SOURCE_PATHS}
    case = parse_json(sources['cases.json'])
    fields(case, ('schema', 'profile', 'modules', 'standard_modules', 'application', 'tests', 'examples'))
    require(type(case['schema']) is int and case['schema'] == 1 and case['profile'] == 'E02-17',
            'unsupported E02 case manifest')
    require(case['modules'] == ['App', 'Checks', 'Configuration'] and
            case['standard_modules'] == list(STANDARD), 'E02 module inventory differs')
    rows = case['application']
    require(isinstance(rows, list) and [r.get('name') for r in rows] == list(APPLICATION),
            'E02 application inventory differs')
    for row in rows:
        fields(row, ('name', 'arguments_hex', 'output'))
        require(isinstance(row['arguments_hex'], list) and
                all(isinstance(x, str) and re.fullmatch('(?:[0-9a-f]{2})*', x) and
                    b'\0' not in bytes.fromhex(x) for x in row['arguments_hex']),
                'invalid application argument bytes')
        require(isinstance(row['output'], str) and re.fullmatch('-?[0-9]+\n', row['output']),
                'invalid application expected output')
    tests = case['tests']
    expected = [('accepted assessment', 'assessment', 'passed'), ('accepted rule', 'rule', 'passed'),
                ('domain rejection remains typed', 'bool', 'passed'),
                ('missing field remains typed', 'bool', 'passed'),
                ('rejected assessment', 'assessment', 'failed'), ('rejected rule', 'rule', 'failed'),
                ('valid configuration', 'bool', 'passed')]
    require(isinstance(tests, list) and [(r.get('name'), r.get('assertion'), r.get('status'))
            for r in tests] == expected, 'E02 canonical test inventory differs')
    for row in tests:
        fields(row, ('name', 'assertion', 'status', 'reason') if row['status'] == 'failed'
               else ('name', 'assertion', 'status'))
        if row['status'] == 'failed':
            require(row['reason'] == {'rule': 'test.rule_violation',
                                     'assessment': 'test.concerns'}[row['assertion']],
                    'E02 assertion reason differs')
    require(case['examples'] == ['positive-settings'], 'E02 documentation inventory differs')
    manifest = tomllib.loads(sources['rava.toml'].decode())
    require(manifest['modules'] == {'App': 'app.rava', 'Checks': 'checks.rava',
                                   'Configuration': 'configuration.rava'} and
            manifest['standard']['modules'] == list(STANDARD) and manifest['grants'] == {},
            'E02 package mappings or grants differ')
    return case, sources


def source_inventory(sources):
    return [{'path': path, 'bytes': len(data), 'sha256': digest(data)}
            for path, data in sorted(sources.items())]


def operation_key(key):
    module = key.get('module', {})
    names = key.get('name', [])
    if (module.get('origin') == 'standard' and key.get('kind') == 'function'
            and len(names) == 1):
        return module.get('domain'), names[0]
    return None


def check_metadata(document, *, bundle_digest, sources, standard_sources, local):
    version = document.get('version')
    require(document.get('schema') == 'rava.tooling' and type(version) is int and version in (1, 3) and
            is_digest(document.get('snapshot')), 'invalid E02 checked metadata')
    inputs = document.get('inputs')
    input_fields = ('toolchain', 'language_profile', 'configuration_digest', 'modules')
    if version == 3:
        input_fields += ('identity_profile', 'package_graph')
    fields(inputs, input_fields)
    if version == 3:
        require(inputs['identity_profile'] == 'project-v1' and inputs['package_graph'] is None,
                'unsupported E02 metadata identity profile or package graph')
    require(digest(canonical(inputs)) == document['snapshot'],
            'metadata snapshot does not bind its inputs')
    expected_sources = {'App': sources['app.rava'], 'Checks': sources['checks.rava'],
                        'Configuration': sources['configuration.rava'], **standard_sources}
    seen = set()
    retained_sources = {}
    for row in document['sources']:
        module = row['module']
        domain = module.get('domain')
        if domain not in expected_sources:
            continue
        require(domain not in seen, 'duplicate metadata source')
        seen.add(domain)
        data = expected_sources[domain]
        require(row['key'] == digest(canonical({'module': module, 'path': row['path']})),
                'metadata logical source key differs')
        retained_sources[row['key']] = (domain, row['digest'], data)
        require(row['digest'] == digest(data) and row['byte_length'] == len(data),
                'metadata source bytes differ: ' + domain)
        require(module.get('origin') == ('standard' if domain.startswith('Rava.') else 'project'),
                'metadata source owner differs: ' + domain)
        if domain.startswith('Rava.'):
            require(module.get('bundle_digest') == bundle_digest, 'metadata bundle differs')
    require(seen == set(expected_sources), 'metadata source inventory incomplete')
    tested_operations = {(module, name) for module, names in OPERATIONS.items() for name in names}
    expected_operations = tested_operations | {
        (module, name) for module, names in DEPENDENCY_OPERATIONS.items() for name in names}
    operations = {}
    for row in document['operations']:
        key = operation_key(row['symbol']['key'])
        if key is None:
            continue
        require(key in expected_operations and key not in operations, 'operation inventory differs')
        require(row['symbol']['snapshot'] == document['snapshot'] and
                row['symbol']['key']['module']['bundle_digest'] == bundle_digest,
                'operation identity differs')
        require(row['completeness'] == 'complete' and set(row['sections']) == set(SECTIONS) and
                all(section.get('state') in ('documented', 'inapplicable') for section in row['sections'].values()),
                'public operation documentation incomplete')
        require(row['signature']['effects'] == [], 'public operation effects differ')
        operations[key] = row
    require(set(operations) == expected_operations, 'public operation inventory incomplete')
    examples = {}
    for row in document['examples']:
        key = operation_key(row['owner']['key'])
        if key not in operations:
            continue
        expected_mode = 'test' if key in tested_operations else 'check'
        require(key not in examples and row['mode'] == expected_mode and row['segments'] and
                row['owner']['snapshot'] == document['snapshot'] and
                row['content_digest'] == digest(row['text'].encode()),
                'operation executable example incomplete or disconnected')
        require('_rava_' not in row['text'], 'operation example uses a private intrinsic')
        check_segments(row, key[0], retained_sources)
        examples[key] = row
    require(set(examples) == expected_operations, 'public executable example inventory incomplete')
    require(isinstance(document['tests'], list) if local else document['tests'] is None,
            'metadata view differs')
    return {key: row for key, row in examples.items() if key in tested_operations}


def check_segments(example, domain, retained):
    data = example['text'].encode()
    offset = 0
    for segment in example['segments']:
        start, end = segment['generated_start'], segment['generated_end']
        original = segment['original']
        require(type(start) is int and type(end) is int and offset == start <= end <= len(data),
                'example segment coverage differs')
        require(original['source'] in retained, 'example source is unknown')
        owner, source_digest, source = retained[original['source']]
        lo, hi = original['start'], original['end']
        require(owner == domain and original['digest'] == source_digest and
                type(lo) is int and type(hi) is int and 0 <= lo <= hi <= len(source) and
                source[lo:hi] == data[start:end], 'example source segment differs')
        # Exact slices must also start/end on scalar boundaries.
        source[:lo].decode('utf-8'); source[:hi].decode('utf-8')
        data[:start].decode('utf-8'); data[:end].decode('utf-8')
        offset = end
    require(offset == len(data), 'example segment suffix missing')


def discovery(rows, case, snapshot):
    found = []
    for row in rows:
        symbol = row['symbol']
        require(symbol['snapshot'] == snapshot, 'test discovery snapshot differs')
        require(symbol['key']['module'] == {'origin': 'project', 'domain': 'Checks'} and
                symbol['key']['kind'] == 'function' and len(symbol['key']['name']) == 1 and
                row['parameters'] == [] and row['effects'] == [], 'test discovery identity differs')
        found.append((symbol['key']['name'][0], row['result']))
    require(sorted(found) == [(r['name'], r['assertion']) for r in case['tests']],
            'canonical test discovery differs')


def check_test_report(report, case, engine, export_digest, snapshot, *, mode):
    require(report.get('schema') == 'rava.test-report' and type(report.get('version')) is int and report['version'] == 1 and
            report.get('mode') == mode and report.get('export_digest') == export_digest and
            report.get('diagnostics') == [], 'canonical test report identity differs')
    if mode == 'list':
        discovery(report['discovered'], case, snapshot)
        require(report['status'] == 'listed' and report['receipts'] == [] and report['examples'] == [],
                'test listing executed or omitted selection')
        return []
    expected = {r['name']: r for r in case['tests']} if mode == 'functions' else {
        name: {'name': name, 'status': 'passed', 'assertion': 'bool'} for name in case['examples']}
    if mode == 'functions':
        discovery(report['discovered'], case, snapshot)
        require(report['examples'] == [], 'function suite unexpectedly includes documentation')
    else:
        require(report['discovered'] == [], 'documentation suite includes function tests')
        selected = [r for r in report['examples'] if r['owner']['key']['module'].get('origin') == 'project']
        require(sorted(r['id'] for r in selected) == case['examples'] and
                all(r['status'] in ('checked', 'illustrative') and r['diagnostics'] == []
                    for r in report['examples']) and
                all(r['status'] == 'checked' for r in selected), 'documentation checks failed or skipped')
    require(report['status'] == ('failed' if mode == 'functions' else 'passed'),
            'canonical suite status differs')
    results, seen = [], set()
    for receipt in report['receipts']:
        test = receipt['test']
        reference = test if mode == 'functions' else test['owner']
        name = test['key']['name'][0] if mode == 'functions' else test['example']
        require(name in expected and name not in seen and reference['snapshot'] == snapshot,
                'canonical receipt selection differs')
        seen.add(name)
        if mode == 'functions':
            require(reference['key']['module'] == {'origin': 'project', 'domain': 'Checks'} and
                    reference['key']['kind'] == 'function' and reference['key']['name'] == [name],
                    'canonical receipt owner differs')
        else:
            require(reference['key'] == {'module': {'origin': 'project', 'domain': 'Configuration'},
                    'kind': 'function', 'name': ['settings codec']}, 'example receipt owner differs')
        row = expected[name]
        require(receipt['schema'] == 'rava.tests' and type(receipt['version']) is int and receipt['version'] == 1 and
                receipt['export_digest'] == export_digest and receipt['engine'] == engine and
                receipt['status'] == row['status'] and receipt['assertion'] == row['status'] and
                receipt['settlement'] == 'completed' and isinstance(receipt['target'], str) and
                receipt['target'] and type(receipt['duration_ms']) is int and receipt['duration_ms'] >= 0,
                'canonical receipt outcome or settlement differs')
        diagnostics = receipt['diagnostics']
        if row['status'] == 'passed':
            require(diagnostics == [], 'successful assertion carries diagnostics')
        else:
            require(len(diagnostics) == 1 and diagnostics[0]['code'] == 'E_TEST' and
                    diagnostics[0]['explanation']['reason'] == row['reason'],
                    'failed assertion lost its exact typed reason')
            require('secret' not in json.dumps(diagnostics), 'protected input leaked into diagnostics')
        results.append({'name': name, 'engine': engine, 'assertion': row['assertion'],
                        'status': row['status'], 'reason': row.get('reason'),
                        'target': receipt['target'], 'export_digest': export_digest})
    require(seen == set(expected), 'canonical test receipt inventory incomplete')
    return results


def verify(compiler, runtime, standard_root, fixture_root, work, call, *, identity):
    """Share exact programs across gates and extracted releases.

    call(command, expected=None, expected_exit=0) returns stdout after settled
    execution. The caller retains commands/logs and rejects signals, interruption
    and unexpected stderr. Returned native triples can run after source removal.
    Each operation program instead runs again as soon as it is built, with its
    source deleted and the standard library moved aside, and is then deleted, so
    the check holds one of them at a time (about 72 MB each with the debug runtime).
    """
    compiler, runtime, standard_root, fixture_root, work = map(Path,
        (compiler, runtime, standard_root, fixture_root, work))
    case, sources = load_fixture(fixture_root)
    pair = {'compiler': artifact(compiler), 'runtime': artifact(runtime)}
    catalog_bytes = read_input(standard_root, 'catalog.json')
    bridge_bytes = read_input(standard_root, 'bridge.json')
    require(digest(catalog_bytes) == identity['bundle_digest'] and
            digest(bridge_bytes) == identity['bridge_digest'], 'E02 payload identity differs')
    catalog = parse_json(catalog_bytes)
    require(catalog['bridge_digest'] == identity['bridge_digest'] and
            sorted(row['domain'] for row in catalog['modules']) == sorted(STANDARD + LATER),
            'E02 installed module inventory differs')
    standard_sources = {}
    for row in catalog['modules']:
        data = read_input(standard_root, row['path'])
        require(row['sha256'] == digest(data) and row['bytes'] == len(data), 'standard source differs')
        standard_sources[row['domain']] = data
    # Checked metadata and locks retain selected modules and their dependencies.
    selected_sources = {domain: standard_sources[domain] for domain in STANDARD_CLOSURE}
    package = work / 'e02-application'
    package.mkdir()
    for path, data in sources.items():
        (package / path).write_bytes(data)
    manifest = package / 'rava.toml'
    command_rows = []
    def invoke(label, command, expected=None, expected_exit=0):
        output = call(command, expected=expected, expected_exit=expected_exit)
        require(isinstance(output, bytes), 'E02 callback must return stdout bytes')
        if expected is not None:
            require(output == expected, 'E02 output differs: ' + label)
        command_rows.append({'label': label, 'expected_exit': expected_exit,
                             'stdout_bytes': len(output), 'stdout_sha256': digest(output)})
        return output
    def data(label, command, expected_exit=0):
        return parse_json(invoke(label, command, expected_exit=expected_exit))
    def successful(label, command):
        value = data(label, command)
        require(value.get('success') is True, label + ' did not report success')
        return value
    binaries = []
    starter = work / 'e02-starter'
    created = data('init', [compiler, 'init', starter, '--name', 'E02 starter', '--json'])
    require(created.get('schema') == 'rava.init' and type(created.get('version')) is int and created['version'] == 1 and
            created.get('status') == 'created' and created.get('published') is True and
            created.get('diagnostics') == [] and
            sorted(created.get('files', [])) == ['application.rava', 'rava.toml'] and
            sorted(p.name for p in starter.iterdir()) == ['application.rava', 'rava.toml'] and
            (starter / 'application.rava').read_text() == STARTER, 'starter publication differs')
    initial = {p.name: p.read_bytes() for p in starter.iterdir()}
    require(initial == starter_sources(), 'starter source bytes differ from agreed template')
    initial_manifest = tomllib.loads(initial['rava.toml'].decode())
    require(initial_manifest['project']['name'] == 'E02 starter' and initial_manifest['grants'] == {} and
            initial_manifest['modules'] == {'Application': 'application.rava'}, 'starter manifest differs')
    successful('init-check', [compiler, 'check', '--manifest', starter / 'rava.toml', '--json'])
    invoke('init-reference', [compiler, 'reference', '--manifest', starter / 'rava.toml'], b'50\n')
    starter_binary = work / 'e02-starter-bin'
    successful('init-build', [compiler, 'build', '--manifest', starter / 'rava.toml', '-o', starter_binary, '--json'])
    invoke('init-native', [starter_binary], b'50\n')
    binaries.append((starter_binary, (), b'50\n'))
    successful('application-check', [compiler, 'check', '--manifest', manifest, '--json'])
    successful('application-lock', [compiler, 'lock', '--manifest', manifest, '--json'])
    lock = parse_json((package / 'rava.lock').read_bytes())
    require(lock['lock_version'] == 2 and lock['standard']['selected'] == list(STANDARD) and
            lock['standard']['bundle_digest'] == identity['bundle_digest'] and
            lock['standard']['bridge_digest'] == identity['bridge_digest'] and
            set(lock['modules']) == set(STANDARD_CLOSURE) | set(case['modules']), 'application lock identity differs')
    for domain in STANDARD_CLOSURE:
        require(lock['modules'][domain]['origin'] == 'standard' and
                lock['modules'][domain]['source_hash'] == digest(standard_sources[domain]),
                'locked standard source differs')
    successful('application-locked-check', [compiler, 'check', '--manifest', manifest, '--locked', '--json'])
    documentation = data('documentation', [compiler, 'doc', '--manifest', manifest, '--json'])
    examples = check_metadata(documentation, bundle_digest=identity['bundle_digest'], sources=sources,
                              standard_sources=selected_sources, local=False)
    explained = data('explain-metadata', [compiler, 'explain', '--manifest', manifest, '--metadata', '--json'])
    require(explained.get('verified') is True and explained.get('facts') and
            explained.get('diagnostics') == [], 'semantic explain envelope incomplete')
    metadata = explained['tooling_metadata']
    local_examples = check_metadata(metadata, bundle_digest=identity['bundle_digest'], sources=sources,
                                    standard_sources=selected_sources, local=True)
    require({key: row['content_digest'] for key, row in examples.items()} ==
            {key: row['content_digest'] for key, row in local_examples.items()},
            'public and local examples differ')
    discovery(metadata['tests'], case, metadata['snapshot'])
    export_digest = digest(canonical(metadata))
    listing = data('test-list', [compiler, 'test', '--manifest', manifest, '--list', '--json'])
    check_test_report(listing, case, None, export_digest, metadata['snapshot'], mode='list')
    tests, doc_tests = [], []
    for engine in ENGINES:
        flags = ['--reference'] if engine == 'reference' else []
        report = data('tests-' + engine, [compiler, 'test', '--manifest', manifest, '--json', *flags], 1)
        tests.extend(check_test_report(report, case, engine, export_digest, metadata['snapshot'], mode='functions'))
        report = data('doc-tests-' + engine, [compiler, 'test', '--manifest', manifest, '--doc', '--json', *flags])
        doc_tests.extend(check_test_report(report, case, engine, export_digest, metadata['snapshot'], mode='documentation'))
    executable = work / 'e02-application-bin'
    successful('application-build', [compiler, 'build', '--manifest', manifest, '--locked', '-o', executable, '--json'])
    application = []
    for row in case['application']:
        arguments = tuple(bytes.fromhex(arg) for arg in row['arguments_hex'])
        os_arguments = [os.fsdecode(arg) for arg in arguments]
        expected = row['output'].encode()
        for engine, command in [('reference', [compiler, 'reference', '--manifest', manifest, '--locked', '--', *os_arguments]),
                                ('native', [executable, '--', *os_arguments])]:
            invoke('application-' + row['name'] + '-' + engine, command, expected)
            application.append({**row, 'engine': engine, 'stdout_sha256': digest(expected)})
        binaries.append((executable, (b'--', *arguments), expected))
    invoke('application-run', [compiler, 'run', '--manifest', manifest, '--locked', '--',
                               *[os.fsdecode(bytes.fromhex(arg)) for arg in case['application'][0]['arguments_hex']]],
           case['application'][0]['output'].encode())
    formatted = work / 'e02-formatted'
    formatted.mkdir()
    for path, raw in sources.items():
        if path.endswith('.rava'):
            raw = invoke('format-' + path, [compiler, 'format', package / path, '--stdout'])
        (formatted / path).write_bytes(raw)
        if path.endswith('.rava'):
            invoke('format-idempotent-' + path, [compiler, 'format', formatted / path, '--stdout'], raw)
    successful('format-check', [compiler, 'check', '--manifest', formatted / 'rava.toml', '--json'])
    for row in case['application']:
        invoke('format-reference-' + row['name'], [compiler, 'reference', '--manifest', formatted / 'rava.toml', '--',
               *[os.fsdecode(bytes.fromhex(arg)) for arg in row['arguments_hex']]], row['output'].encode())
    operations = []
    for index, (key, example) in enumerate(sorted(examples.items())):
        source = work / f'e02-operation-{index}.rava'
        source.write_text(example['text'])
        binary = work / f'e02-operation-{index}'
        invoke(f'operation-{index}-reference', [compiler, 'reference', source], b'true\n')
        successful(f'operation-{index}-build', [compiler, 'build', source, '-o', binary, '--json'])
        invoke(f'operation-{index}-native', [binary], b'true\n')
        operations.append({'module': key[0], 'name': key[1], 'example': example['id'],
                           'source_sha256': example['content_digest'], 'engines': list(ENGINES),
                           'output': 'true\n', 'native': artifact(binary)})
        source.unlink()
        aside = standard_root.with_name(standard_root.name + ' moved aside')
        standard_root.rename(aside)
        try:
            invoke(f'operation-{index}-without-sources', [binary], b'true\n')
        finally:
            aside.rename(standard_root)
        binary.unlink()
    require(load_fixture(fixture_root)[1] == sources and
            {path: (package / path).read_bytes() for path in sources} == sources,
            'qualification changed fixture sources')
    require(read_input(standard_root, 'catalog.json') == catalog_bytes and
            read_input(standard_root, 'bridge.json') == bridge_bytes and
            all(read_input(standard_root, row['path']) == standard_sources[row['domain']]
                for row in catalog['modules']), 'standard payload changed during qualification')
    require({'compiler': artifact(compiler), 'runtime': artifact(runtime)} == pair,
            'compiler/runtime changed during qualification')
    report = {'schema': 'rava.e02-qualification', 'version': 1, 'status': 'passed',
              'scope': SCOPE,
              'pair': pair, 'identity': {key: identity[key] for key in ('bundle_digest', 'bridge_digest')},
              'fixture_sources': source_inventory(sources), 'engines': list(ENGINES),
              'application': application, 'tests': tests, 'documentation_tests': doc_tests,
              'operations': operations, 'commands': command_rows,
              'metadata': {'snapshot': metadata['snapshot'], 'export_digest': export_digest},
              'lock_sha256': digest((package / 'rava.lock').read_bytes()),
              'init_sources': source_inventory(initial), 'init_native': artifact(starter_binary),
              'application_native': artifact(executable),
              'source_removed_native': 'pending-caller-recheck'}
    validate_report(report, compiler_sha256=pair['compiler']['sha256'], runtime_sha256=pair['runtime']['sha256'],
                    bundle_digest=identity['bundle_digest'], bridge_digest=identity['bridge_digest'],
                    fixture_root=fixture_root)
    return report, binaries


def validate_report(report, *, compiler_sha256, runtime_sha256, bundle_digest, bridge_digest, fixture_root,
                    require_source_removed=False):
    """Reject missing/duplicate rows and identity drift before parent retention."""
    case, sources = load_fixture(fixture_root)
    report_fields = ('schema', 'version', 'status', 'scope', 'pair', 'identity', 'fixture_sources',
                     'engines', 'application', 'tests', 'documentation_tests', 'operations', 'commands',
                     'metadata', 'lock_sha256', 'init_sources', 'init_native', 'application_native',
                     'source_removed_native')
    fields(report, (*report_fields, 'processes') if 'processes' in report else report_fields)
    require(report['scope'] == SCOPE and report['init_sources'] == source_inventory(starter_sources()),
            'E02 scope or starter source identity differs')
    fields(report['pair'], ('compiler', 'runtime'))
    fields(report['identity'], ('bundle_digest', 'bridge_digest'))
    fields(report['metadata'], ('snapshot', 'export_digest'))
    for value in (*report['pair'].values(), report['init_native'], report['application_native']):
        fields(value, ('bytes', 'sha256'))
    for category in ('fixture_sources', 'init_sources'):
        require(isinstance(report[category], list), 'E02 source inventory must be a list')
        for row in report[category]:
            fields(row, ('path', 'bytes', 'sha256'))
            require(type(row['bytes']) is int and row['bytes'] > 0 and is_digest(row['sha256']),
                    'E02 source inventory type differs')
    for category in ('application', 'tests', 'documentation_tests', 'operations', 'commands'):
        require(isinstance(report[category], list), 'E02 record inventory must be a list')
    require(report.get('schema') == 'rava.e02-qualification' and type(report.get('version')) is int and report['version'] == 1 and
            report.get('status') == 'passed' and report.get('engines') == list(ENGINES), 'invalid E02 report')
    require(report['pair']['compiler']['sha256'] == compiler_sha256 and
            report['pair']['runtime']['sha256'] == runtime_sha256 and
            report['identity'] == {'bundle_digest': bundle_digest, 'bridge_digest': bridge_digest} and
            report['fixture_sources'] == source_inventory(sources), 'E02 report source or artifact identity differs')
    require(all(is_digest(value['sha256']) and type(value['bytes']) is int and value['bytes'] > 0
                for value in (*report['pair'].values(), report['init_native'], report['application_native'])),
            'E02 native artifact identity missing')
    expected = {(row['name'], engine): row for row in case['application'] for engine in ENGINES}
    seen = set()
    for row in report['application']:
        fields(row, ('name', 'arguments_hex', 'output', 'engine', 'stdout_sha256'))
        key = row['name'], row['engine']
        require(key in expected and key not in seen, 'E02 application report inventory differs')
        seen.add(key)
        require(all(row[field] == expected[key][field] for field in ('arguments_hex', 'output')) and
                row['stdout_sha256'] == digest(row['output'].encode()), 'E02 application result differs')
    require(seen == set(expected), 'E02 application report incomplete')
    for category, inventory in [('tests', case['tests']), ('documentation_tests', [
            {'name': name, 'assertion': 'bool', 'status': 'passed'} for name in case['examples']])]:
        expected = {(row['name'], engine): row for row in inventory for engine in ENGINES}
        seen = set()
        for row in report[category]:
            fields(row, ('name', 'engine', 'assertion', 'status', 'reason', 'target', 'export_digest'))
            require(isinstance(row['target'], str) and bool(row['target']), 'E02 target must be a name')
            key = row['name'], row['engine']
            require(key in expected and key not in seen, 'E02 assertion report inventory differs')
            seen.add(key)
            require(all(row[field] == expected[key][field] for field in ('assertion', 'status')) and
                    row['reason'] == expected[key].get('reason') and
                    row['export_digest'] == report['metadata']['export_digest'] and row['target'],
                    'E02 assertion report differs')
        require(seen == set(expected), 'E02 assertion report incomplete')
    require(len({row['target'] for row in report['tests'] + report['documentation_tests']}) == 1,
            'E02 receipt targets differ')
    expected = {(domain, name) for domain, names in OPERATIONS.items() for name in names}
    seen = set()
    for row in report['operations']:
        fields(row, ('module', 'name', 'example', 'source_sha256', 'engines', 'output', 'native'))
        fields(row['native'], ('bytes', 'sha256'))
        require(isinstance(row['example'], str) and re.fullmatch('[a-z][a-z0-9-]{0,63}', row['example']) and
                type(row['native']['bytes']) is int, 'E02 operation record type differs')
        key = row['module'], row['name']
        require(key in expected and key not in seen and row['engines'] == list(ENGINES) and
                row['output'] == 'true\n' and row['example'] and is_digest(row['source_sha256']) and
                is_digest(row['native']['sha256']) and row['native']['bytes'] > 0,
                'E02 operation report differs')
        seen.add(key)
    require(seen == expected, 'E02 operation report incomplete')
    commands = report['commands']
    for row in commands:
        fields(row, ('label', 'expected_exit', 'stdout_bytes', 'stdout_sha256'))
        require(isinstance(row['label'], str) and type(row['expected_exit']) is int and
                type(row['stdout_bytes']) is int, 'E02 command record type differs')
    unique([row['label'] for row in commands], 'duplicate E02 command evidence')
    required_commands = {'init', 'init-check', 'init-reference', 'init-build', 'init-native',
                         'application-check', 'application-lock', 'application-locked-check',
                         'documentation', 'explain-metadata', 'test-list', 'tests-reference',
                         'tests-native', 'doc-tests-reference', 'doc-tests-native',
                         'application-build', 'application-run', 'format-check'}
    required_commands.update('application-' + row['name'] + '-' + engine
                             for row in case['application'] for engine in ENGINES)
    required_commands.update('format-reference-' + row['name'] for row in case['application'])
    required_commands.update(prefix + path for path in SOURCE_PATHS if path.endswith('.rava')
                             for prefix in ('format-', 'format-idempotent-'))
    required_commands.update(f'operation-{index}-{stage}' for index in range(len(expected))
                             for stage in ('reference', 'build', 'native', 'without-sources'))
    require({row['label'] for row in commands} == required_commands, 'E02 command inventory incomplete')
    require(commands and all(is_digest(row['stdout_sha256']) and row['stdout_bytes'] >= 0 and
            row['expected_exit'] == (1 if row['label'] in ('tests-reference', 'tests-native') else 0)
            for row in commands), 'E02 command evidence differs')
    require(is_digest(report['metadata']['snapshot']) and is_digest(report['metadata']['export_digest']) and
            is_digest(report['lock_sha256']), 'E02 metadata binding missing')
    removed = report['source_removed_native']
    if require_source_removed or removed != 'pending-caller-recheck':
        require(isinstance(removed, dict), 'E02 source-removed native qualification incomplete')
        fields(removed, ('status', 'cases', 'results'))
        require(type(removed['cases']) is int and isinstance(removed['results'], list),
                'E02 source-removed native qualification type differs')
        for row in removed['results']:
            fields(row, ('binary_sha256', 'arguments_hex', 'stdout_sha256'))
        expected_removed = [{'binary_sha256': report['init_native']['sha256'],
                             'arguments_hex': [], 'stdout_sha256': digest(b'50\n')}]
        expected_removed.extend({'binary_sha256': report['application_native']['sha256'],
                                 'arguments_hex': [b'--'.hex(), *row['arguments_hex']],
                                 'stdout_sha256': digest(row['output'].encode())} for row in case['application'])
        require(isinstance(removed, dict) and removed.get('status') == 'passed' and
                removed.get('cases') == len(expected_removed) and removed.get('results') == expected_removed,
                'E02 source-removed native qualification incomplete')
    if 'processes' in report:
        validate_processes(report)
    return report


def validate_processes(report):
    rows = report['processes']
    removed = report['source_removed_native']
    require(isinstance(removed, dict) and isinstance(rows, list) and
            len(rows) == 3 + len(report['commands']) + removed['cases'], 'E02 process closure differs')
    common = ('expected_exit', 'command', 'log', 'status', 'elapsed_ns', 'exit_code',
              'peak_rss_bytes', 'user_cpu_ns', 'system_cpu_ns', 'memory_method', 'stdout_sha256')
    for row in rows:
        fields(row, (*common, 'error') if row.get('expected_exit') == 1 else common)
        require(type(row['expected_exit']) is int and row['expected_exit'] in (0, 1) and
                type(row['exit_code']) is int and row['exit_code'] == row['expected_exit'] and
                row['status'] == ('failed' if row['expected_exit'] else 'passed') and
                (not row['expected_exit'] or row['error'] == 'process exited 1') and
                all(type(row[key]) is int and row[key] >= 0 for key in
                    ('elapsed_ns', 'peak_rss_bytes', 'user_cpu_ns', 'system_cpu_ns')) and
                isinstance(row['command'], list) and bool(row['command']) and
                all(isinstance(arg, str) and '\0' not in arg for arg in row['command']) and
                isinstance(row['log'], str) and bool(row['log']) and
                isinstance(row['memory_method'], str) and bool(row['memory_method']) and
                is_digest(row['stdout_sha256']), 'E02 process record differs')
    for command, process in zip(report['commands'], rows[3:]):
        require(command['expected_exit'] == process['expected_exit'] and
                command['stdout_sha256'] == process['stdout_sha256'], 'E02 command log binding differs')
    for native, process in zip(removed['results'], rows[3 + len(report['commands']):]):
        require(process['expected_exit'] == 0 and process['stdout_sha256'] == native['stdout_sha256'] and
                [os.fsencode(arg).hex() for arg in process['command'][1:]] == native['arguments_hex'],
                'E02 source-removed command binding differs')


class CommandRunner:
    """Retain separated bounded streams and exact normal process exit evidence."""
    def __init__(self, cwd, env, logs):
        self.cwd, self.env, self.logs = cwd, env, logs
        self.rows = []

    def __call__(self, command, *, expected=None, expected_exit=0):
        require(type(expected_exit) is int and expected_exit in (0, 1), 'unsupported expected exit')
        log = self.logs / f'{len(self.rows):04d}'
        command = [os.fsdecode(arg) for arg in command]
        try:
            record, stdout, stderr = run_process(command, self.cwd, self.env, log,
                                                 timeout=180, log_limit=COMMAND_LOG_LIMIT)
        except ProcessFailure as error:
            self.rows.append({'expected_exit': expected_exit, **error.record})
            if (expected_exit == 0 or error.record.get('exit_code') != expected_exit or
                    error.record.get('error') != f'process exited {expected_exit}'):
                raise
            stdout, stderr = (log / 'stdout.log').read_bytes(), (log / 'stderr.log').read_bytes()
        else:
            self.rows.append({'expected_exit': expected_exit, **record})
            require(record['exit_code'] == expected_exit, 'E02 expected failure was accepted')
        require(not stderr, f'E02 command wrote unexpected stderr; see {log}')
        require(expected is None or stdout == expected, f'E02 command output differs; see {log}')
        return stdout


def interrupt(number, _frame):
    # run_process catches BaseException, settles its owned group and retains a
    # failed process record. Outside a process, main records the interruption.
    raise KeyboardInterrupt(f'E02 qualification interrupted by signal {number}')


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--workspace', type=Path, default=ROOT)
    parser.add_argument('--compiler', type=Path, required=True)
    parser.add_argument('--runtime', type=Path, required=True)
    parser.add_argument('--payload-tool', type=Path, required=True)
    parser.add_argument('--report', type=Path, required=True)
    args = parser.parse_args(argv)
    args.report.parent.mkdir(parents=True, exist_ok=True)
    logs = Path(tempfile.mkdtemp(prefix='e02-processes-', dir=args.report.parent.resolve()))
    previous = {}
    runner = None
    env = {key: value for key, value in os.environ.items() if not key.startswith('RAVA_')}
    if 'RAVA_CLANG' in os.environ:
        env['RAVA_CLANG'] = os.environ['RAVA_CLANG']
    env['RAVA_RUNTIME_LIB'] = str(args.runtime.resolve())
    result = {'schema': 'rava.e02-qualification', 'version': 1, 'status': 'failed'}
    try:
        for number in (signal.SIGINT, signal.SIGTERM):
            previous[number] = signal.signal(number, interrupt)
        work = Path(tempfile.mkdtemp(prefix='rava e02 qualification '))
        result['work'] = str(work)
        try:
            runner = CommandRunner(work, env, logs)
            call = runner
            payload_tool = args.payload_tool.resolve()
            identity = parse_json(call([payload_tool, '--json']))
            library = work / 'library'
            call([payload_tool, '--write', library])
            call([payload_tool, '--check', library])
            env['RAVA_STANDARD_LIBRARY'] = str(library)
            result, binaries = verify(args.compiler.resolve(), args.runtime.resolve(), library,
                args.workspace.resolve() / 'examples/complete/e02', work, call, identity=identity)
            for directory in ('e02-application', 'e02-formatted', 'e02-starter', 'library'):
                shutil.rmtree(work / directory)
            removed_results = []
            for binary, arguments, expected in binaries:
                actual = call([binary, *[os.fsdecode(arg) for arg in arguments]], expected=expected)
                removed_results.append({'binary_sha256': artifact(binary)['sha256'],
                                        'arguments_hex': [arg.hex() for arg in arguments],
                                        'stdout_sha256': digest(actual)})
            result['source_removed_native'] = {'status': 'passed', 'cases': len(binaries),
                                               'results': removed_results}
            validate_report(result, compiler_sha256=result['pair']['compiler']['sha256'],
                            runtime_sha256=result['pair']['runtime']['sha256'],
                            bundle_digest=identity['bundle_digest'], bridge_digest=identity['bridge_digest'],
                            fixture_root=args.workspace.resolve() / 'examples/complete/e02',
                            require_source_removed=True)
        finally:
            if result.get('status') == 'passed' and isinstance(result.get('source_removed_native'), dict) and result['source_removed_native'].get('status') == 'passed':
                shutil.rmtree(work)
    except (OSError, ValueError, KeyError, TypeError, ProcessFailure, KeyboardInterrupt) as error:
        result = {'schema': 'rava.e02-qualification', 'version': 1, 'status': 'failed', 'error': str(error),
                  'retained_work': str(work) if 'work' in locals() else None}
    finally:
        for number, handler in previous.items():
            signal.signal(number, handler)
    result['processes'] = runner.rows if runner is not None else []
    if result['status'] == 'passed':
        try:
            validate_report(result, compiler_sha256=result['pair']['compiler']['sha256'],
                            runtime_sha256=result['pair']['runtime']['sha256'],
                            bundle_digest=result['identity']['bundle_digest'],
                            bridge_digest=result['identity']['bridge_digest'],
                            fixture_root=args.workspace.resolve() / 'examples/complete/e02',
                            require_source_removed=True)
        except (ValueError, KeyError, TypeError) as error:
            result = {'schema': 'rava.e02-qualification', 'version': 1, 'status': 'failed',
                      'error': str(error), 'processes': result['processes']}
    args.report.write_bytes(canonical(result))
    print(json.dumps({key: result[key] for key in ('schema', 'version', 'status')}))
    return int(result['status'] != 'passed')


if __name__ == '__main__':
    raise SystemExit(main())
