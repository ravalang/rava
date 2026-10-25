"""Independent standard-library reconstruction and qualification mutation checks."""
from contextlib import contextmanager
import json
import re
import copy
import os
from pathlib import Path
import shutil
import sys
import signal
import subprocess
import time
import tempfile
import unittest
from unittest.mock import patch
import check_stdlib as c


class StandardLibraryTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temporary = tempfile.TemporaryDirectory(prefix='rava identity inputs ')
        cls.root = Path(cls.temporary.name)
        paths = {'Cargo.toml', 'Cargo.lock', 'stdlib/modules.json', 'stdlib/bridge-sources.json',
                 'stdlib/bridge-signatures.json', 'stdlib/bridge-dependencies.json', 'stdlib/unicode/inputs.json', 'stdlib/compiler-sources.json',
                 'crates/rava-compiler/tests/fixtures/standard-string.json',
                 'crates/rava-compiler/tests/fixtures/standard-list.json',
                 'crates/rava-compiler/tests/fixtures/standard-mathematics.json',
                 'crates/rava-compiler/tests/fixtures/standard-binary.json',
                 'crates/rava-compiler/tests/fixtures/standard-pattern.json',
                 'crates/rava-compiler/tests/fixtures/standard-protocols.json',
                 'crates/rava-compiler/tests/fixtures/standard-csv.json',
                 'crates/rava-compiler/tests/fixtures/standard-toml.json',
                 'crates/rava-compiler/tests/fixtures/standard-time.json', 'crates/rava-compiler/tests/fixtures/standard-time-host.rava',
                 'crates/rava-compiler/tests/fixtures/standard-console.json', 'crates/rava-compiler/tests/fixtures/standard-console-host.rava',
                 'crates/rava-compiler/tests/fixtures/standard-files.json', 'crates/rava-compiler/tests/fixtures/standard-files-host.rava'}
        compiler_inputs = json.loads((c.ROOT / 'stdlib/compiler-sources.json').read_text())
        paths.update(compiler_inputs['compiler'])
        paths.update(compiler_inputs['catalog'])
        paths.update(json.loads((c.ROOT / 'stdlib/bridge-sources.json').read_text())['sources'])
        paths.update(row['path'] for row in json.loads((c.ROOT / 'stdlib/unicode/inputs.json').read_text())['inputs'])
        paths.update('stdlib/' + row['path'] for row in json.loads((c.ROOT / 'stdlib/modules.json').read_text())['modules'])
        for path in paths:
            target = cls.root / path
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(c.ROOT / path, target)
        cls.baseline = c.expected_payload(cls.root)

    @classmethod
    def tearDownClass(cls):
        cls.temporary.cleanup()

    @contextmanager
    def changed(self, path, transform):
        target = self.root / path
        before = target.read_bytes()
        target.write_bytes(transform(before))
        try:
            yield
        finally:
            target.write_bytes(before)

    @contextmanager
    def changed_json(self, path, transform):
        def update(raw):
            value = json.loads(raw)
            transform(value)
            return c.canonical(value)
        with self.changed(path, update):
            yield

    def test_documentation_examples_use_the_single_module_dependency_closure(self):
        modules = {row['domain']: row for row in
                   json.loads((self.root / 'stdlib/modules.json').read_text())['modules']}

        def check():
            for domain, row in modules.items():
                allowed, pending = set(), [domain]
                while pending:
                    dependency = pending.pop()
                    if dependency not in allowed:
                        allowed.add(dependency)
                        pending.extend(modules[dependency]['dependencies'])
                source = (self.root / 'stdlib' / row['path']).read_text()
                imports = set(re.findall(r'^\s*##\s+import\s+(Rava\.[\w.]+)\s+as\s+', source, re.M))
                self.assertFalse(imports - allowed,
                                 f'{domain} documentation imports unadmitted modules: {sorted(imports - allowed)}')

        check()
        with self.changed('stdlib/Rava/Mathematics.rava',
                          lambda raw: raw + b'\n## import Rava.Unknown.Child as Missing\n'):
            with self.assertRaisesRegex(AssertionError, r'Rava\.Unknown\.Child'):
                check()

    def test_list_composition_requires_complete_public_coverage(self):
        case = c.list_composition(self.root)
        self.assertEqual(len(case['operations']), 15)
        with self.changed_json('crates/rava-compiler/tests/fixtures/standard-list.json',
                               lambda value: value['operations'].pop()):
            with self.assertRaisesRegex(ValueError, 'every public operation'):
                c.list_composition(self.root)

    def test_list_source_case_omission_invalidates_coverage(self):
        path = 'crates/rava-compiler/tests/fixtures/standard-list.json'
        with self.changed_json(path, lambda v: v.update(source=v['source'].replace('call case0()', 'call case1()'))):
            with self.assertRaisesRegex(ValueError, 'executable cases'):
                c.list_composition(self.root)

    def test_numeric_composition_requires_every_operation_and_executable_case(self):
        case = c.numeric_composition(self.root)
        self.assertEqual(len({(r['module'], r['operation']) for r in case['cases']}), 54)
        path = 'crates/rava-compiler/tests/fixtures/standard-mathematics.json'
        with self.changed_json(path, lambda v: v.update(source=v['source'].replace('call case0()', 'call case1()'))):
            with self.assertRaisesRegex(ValueError, 'executable cases'):
                c.numeric_composition(self.root)
        with self.changed_json(path, lambda v: v.update(cases=[r for r in v['cases'] if r['operation'] != 'approximate pi'])):
            with self.assertRaisesRegex(ValueError, 'every public operation'):
                c.numeric_composition(self.root)

    def test_binary_composition_requires_every_operation_and_executable_case(self):
        case = c.binary_composition(self.root)
        self.assertEqual(len({r['operation'] for r in case['cases']}), 8)
        path = 'crates/rava-compiler/tests/fixtures/standard-binary.json'
        with self.changed_json(path, lambda v: v.update(source=v['source'].replace('call case0()', 'call case1()'))):
            with self.assertRaisesRegex(ValueError, 'executable cases'):
                c.binary_composition(self.root)
        with self.changed_json(path, lambda v: v.update(cases=[r for r in v['cases'] if r['operation'] != 'write float'])):
            with self.assertRaisesRegex(ValueError, 'every public operation'):
                c.binary_composition(self.root)

    def test_pattern_composition_requires_every_operation_and_executable_case(self):
        case = c.pattern_composition(self.root)
        self.assertEqual(len({r['operation'] for r in case['cases']}), 14)
        path = 'crates/rava-compiler/tests/fixtures/standard-pattern.json'
        with self.changed_json(path, lambda v: v.update(source=v['source'].replace('call case0()', 'call case1()'))):
            with self.assertRaisesRegex(ValueError, 'executable cases'):
                c.pattern_composition(self.root)
        with self.changed_json(path, lambda v: v.update(cases=[r for r in v['cases'] if r['operation'] != 'pattern source'])):
            with self.assertRaisesRegex(ValueError, 'every public operation'):
                c.pattern_composition(self.root)

    def test_protocol_composition_requires_every_operation_and_executable_case(self):
        case = c.protocol_composition(self.root)
        self.assertEqual(len({r['operation'] for r in case['cases']}), 35)
        path = 'crates/rava-compiler/tests/fixtures/standard-protocols.json'
        with self.changed_json(path, lambda v: v.update(source=v['source'].replace('call case0()', 'call case1()'))):
            with self.assertRaisesRegex(ValueError, 'executable cases'):
                c.protocol_composition(self.root)
        with self.changed_json(path, lambda v: v.update(cases=[r for r in v['cases'] if r['operation'] != 'render url'])):
            with self.assertRaisesRegex(ValueError, 'every public operation'):
                c.protocol_composition(self.root)

    def test_csv_composition_binds_independent_corpus_and_public_operations(self):
        case = c.csv_composition(self.root)
        self.assertEqual(len(case['labels']), 84)
        with self.changed_json('crates/rava-compiler/tests/fixtures/standard-csv.json', lambda v: v.update(source=v['source'].replace('call case0()', 'call case1()'))):
            with self.assertRaisesRegex(ValueError, 'corpus identity differs'):
                c.csv_composition(self.root)
        with self.changed('stdlib/Rava/Csv.rava', lambda b: b.replace(b'public def csv codec()', b'public def missing codec()')):
            with self.assertRaisesRegex(ValueError, 'every public operation'):
                c.csv_composition(self.root)

    def test_toml_composition_binds_independent_corpus_and_public_operations(self):
        case = c.toml_composition(self.root)
        self.assertEqual(len(case['labels']), 88)
        with self.changed_json('crates/rava-compiler/tests/fixtures/standard-toml.json', lambda v: v.update(source=v['source'].replace('call case0()', 'call case1()'))):
            with self.assertRaisesRegex(ValueError, 'corpus identity differs'):
                c.toml_composition(self.root)
        with self.changed('stdlib/Rava/Toml.rava', lambda b: b.replace(b'public def toml codec()', b'public def missing codec()')):
            with self.assertRaisesRegex(ValueError, 'every public operation'):
                c.toml_composition(self.root)

    def test_console_composition_covers_public_operations_and_binds_fixtures(self):
        case, host = c.console_composition(self.root)
        self.assertEqual(len(case['labels']), 25)
        self.assertIn('standard input', host)
        for name in ('standard-console.json', 'standard-console-host.rava'):
            with self.changed('crates/rava-compiler/tests/fixtures/' + name, lambda b: b + b' '):
                with self.assertRaises(ValueError):
                    c.console_composition(self.root)

    def test_time_composition_covers_public_operations_and_binds_fixtures(self):
        case, host = c.time_composition(self.root)
        self.assertEqual(len(case['labels']), 35)
        self.assertIn('start stopwatch', host)
        for name in ('standard-time.json', 'standard-time-host.rava'):
            with self.changed('crates/rava-compiler/tests/fixtures/' + name, lambda b: b + b' '):
                with self.assertRaises(ValueError):
                    c.time_composition(self.root)

    def test_files_composition_covers_every_operation_and_binds_both_fixtures(self):
        pure, host = c.files_composition(self.root)
        self.assertEqual(len(pure['labels']), 23)
        self.assertIn('call Files.finish temporary directory', host)
        for path in ['crates/rava-compiler/tests/fixtures/standard-files.json',
                     'crates/rava-compiler/tests/fixtures/standard-files-host.rava']:
            with self.changed(path, lambda raw: raw + b' '):
                with self.assertRaises(ValueError):
                    c.files_composition(self.root)

    def test_reconstruction_is_deterministic_and_binds_every_payload_byte(self):
        self.assertEqual(c.expected_payload(self.root), self.baseline)
        catalog = json.loads(self.baseline['catalog.json'])
        bridge = json.loads(self.baseline['bridge.json'])
        self.assertEqual(catalog['bridge_digest'], c.digest(self.baseline['bridge.json']))
        self.assertEqual(bridge['unicode_data_manifest_digest'], c.digest(self.baseline['unicode/inputs.json']))
        for row in catalog['modules']:
            self.assertEqual((row['bytes'], row['sha256']),
                             (len(self.baseline[row['path']]), c.digest(self.baseline[row['path']])))
        self.assertEqual(c.canonical({'z': [1, True, None], 'a': 'é😀\n'}),
                         b'{"a":"\\u00e9\\ud83d\\ude00\\n","z":[1,true,null]}\n')

    def test_each_reviewed_bridge_source_changes_both_identities(self):
        paths = json.loads((self.root / 'stdlib/bridge-sources.json').read_text())['sources']
        required = {'crates/rava-compiler/src/elaboration/resources.rs', 'crates/rava-core/src/resources.rs',
                    'crates/rava-codegen/src/lib.rs', 'crates/rava-reference/src/lib.rs'}
        self.assertTrue(required <= set(paths))
        for path in paths:
            with self.subTest(path=path), self.changed(path, lambda b: b + b'\n'):
                updated = c.expected_payload(self.root)
                self.assertNotEqual(updated['bridge.json'], self.baseline['bridge.json'])
                self.assertNotEqual(updated['catalog.json'], self.baseline['catalog.json'])

    def test_compiler_identity_preimages_cover_both_declared_source_inventories(self):
        inputs = json.loads((self.root / 'stdlib/compiler-sources.json').read_bytes())
        for field, name in (('compiler', 'compiler-sources'), ('catalog', 'core-catalog')):
            key = f'identity/{name}.json'
            raw = self.baseline[key]
            record = json.loads(raw)
            self.assertEqual(set(record), {'schema', 'sources'})
            self.assertEqual(record['schema'], 1)
            self.assertEqual(raw, c.canonical(record))
            self.assertEqual([row['path'] for row in record['sources']], sorted(inputs[field]))
            for row in record['sources']:
                data = (self.root / row['path']).read_bytes()
                self.assertEqual(row, {'path': row['path'], 'bytes': len(data),
                                       'sha256': c.digest(data)})
            with self.changed(inputs[field][-1], lambda b: b + b'\n'):
                self.assertNotEqual(c.expected_payload(self.root)[key], raw)
        with self.changed_json('stdlib/compiler-sources.json',
                               lambda value: [value[field].reverse() for field in ('compiler', 'catalog')]):
            self.assertEqual(c.expected_payload(self.root), self.baseline)

    def test_compiler_identity_rejects_malformed_and_ambiguous_input_inventories(self):
        mutations = [lambda v: v.update(schema=True), lambda v: v.update(schema=2),
                     lambda v: v.update(extra=[]), lambda v: v.pop('catalog')]
        for field in ('compiler', 'catalog'):
            mutations.extend([
                lambda v, f=field: v.update({f: []}),
                lambda v, f=field: v.update({f: 'source.rs'}),
                lambda v, f=field: v[f].append(v[f][0]),
                lambda v, f=field: v[f].append('../source.rs'),
                lambda v, f=field: v[f].append('/source.rs'),
                lambda v, f=field: v[f].append(1),
            ])
        for index, mutation in enumerate(mutations):
            with self.subTest(index=index), self.changed_json('stdlib/compiler-sources.json', mutation):
                with self.assertRaises(ValueError):
                    c.expected_payload(self.root)

    def test_schema_two_reconstructs_all_modules_and_keeps_string_matrix_scope(self):
        bridge = json.loads(self.baseline['bridge.json'])
        catalog = json.loads(self.baseline['catalog.json'])
        signatures = bridge['signature_table']
        c.signatures_valid(signatures)
        self.assertEqual(bridge['bridge_schema'], 2)
        self.assertEqual([row['module'] for row in signatures['modules']], sorted(c.BRIDGE_CODES))
        self.assertEqual([row['domain'] for row in catalog['modules']], sorted(c.BRIDGE_CODES))
        self.assertEqual(sum(len(row['operations']) for row in signatures['modules']), 346)
        self.assertEqual(sum(len(row['types']) for row in signatures['modules']), 279)
        self.assertEqual(len(c.signature_module(signatures, 'Rava.String')['operations']), 43)
        failure = c.signature_module(signatures, 'Rava.Failure')['types'][0]
        self.assertEqual(failure['name'], 'Rava.Failure.Failure<Rava.Codec.FieldIssue,Rava.Codec.CodecContext>')
        self.assertEqual([f['type'] for f in failure['fields']], ['Rava.Codec.FieldIssue', 'Rava.Codec.CodecContext'])
        for row in catalog['modules']:
            self.assertEqual(c.digest(self.baseline[row['path']]), row['sha256'])

    def test_schema_two_rejects_every_well_formed_operation_contract_mutation(self):
        original = json.loads(self.baseline['bridge-signatures.json'])
        for module_index, module in enumerate(original['modules']):
            for index, operation in enumerate(module['operations']):
                for field in ('result', 'name', 'label', 'type'):
                    value = copy.deepcopy(original)
                    op = value['modules'][module_index]['operations'][index]
                    if field in ('label', 'type') and not op['parameters']:
                        op['parameters'] = [{'label': 'changed', 'type': 'Bool'}]
                    if field == 'result': op['result'] = 'Bool' if op['result'] != 'Bool' else 'Int'
                    elif field == 'name':
                        op['name'] = 'changed operation'
                        op['intrinsic'] = '_rava_' + module['module'].removeprefix('Rava.').lower() + '_changed_operation'
                    elif field == 'label': op['parameters'][0]['label'] = 'changed'
                    else: op['parameters'][0]['type'] = 'Bool' if op['parameters'][0]['type'] != 'Bool' else 'Int'
                    with self.subTest(module=module['module'], code=operation['code'], field=field):
                        with self.assertRaisesRegex(ValueError, 'contract differs'):
                            c.signatures_valid(value)

    def test_schema_two_rejects_each_changed_type_and_incomplete_module_inventory(self):
        original = json.loads(self.baseline['bridge-signatures.json'])
        for mi, module in enumerate(original['modules']):
            for ti, layout in enumerate(module['types']):
                value = copy.deepcopy(original)
                changed = value['modules'][mi]['types'][ti]
                if layout['kind'] == 'opaque':
                    changed['binding'] = 'Int'
                else:
                    members = 'fields' if layout['kind'] == 'record' else 'cases'
                    changed[members][0]['name'] = 'Changed'
                with self.subTest(layout=layout['name']), self.assertRaises(ValueError):
                    c.signatures_valid(value)
        for mutate in (lambda v: v.update(bridge_schema=True), lambda v: v.update(bridge_schema=1),
                       lambda v: v['modules'].pop(), lambda v: v['modules'].reverse(),
                       lambda v: v['modules'][0]['operations'].pop(),
                       lambda v: v['modules'][1]['types'].pop(),
                       lambda v: next(m for m in v['modules'] if m['module'] == 'Rava.Failure')['types'][0]['fields'].reverse(),
                       lambda v: v['modules'][0]['types'][0]['cases'].reverse()):
            value = copy.deepcopy(original)
            mutate(value)
            with self.assertRaises(ValueError): c.signatures_valid(value)

    def test_source_change_updates_catalog_and_retains_the_bridge_identity(self):
        with self.changed('stdlib/Rava/String.rava', lambda b: b + b'\n'):
            updated = c.expected_payload(self.root)
            self.assertNotEqual(updated['catalog.json'], self.baseline['catalog.json'])
            self.assertEqual(updated['bridge.json'], self.baseline['bridge.json'])

    def test_pinned_unicode_mutation_and_dependency_checksum_are_rejected(self):
        unicode = json.loads((self.root / 'stdlib/unicode/inputs.json').read_text())
        for row in unicode['inputs']:
            with self.subTest(path=row['path']), self.changed(row['path'], lambda b: b + b' '):
                with self.assertRaisesRegex(ValueError, 'identity differs'):
                    c.expected_payload(self.root)
        with self.changed_json('stdlib/bridge-dependencies.json', lambda v: v['dependencies'][0].update(sha256='0' * 64)):
            with self.assertRaisesRegex(ValueError, 'dependency identity differs'):
                c.expected_payload(self.root)

    def test_pattern_profile_identity_is_closed_and_versioned(self):
        for mutation in [lambda v: v.update(profiles=[]),
                         lambda v: v['profiles'][0].update(unicode='17.0.0'),
                         lambda v: v['profiles'][0].update(profile='rava-pattern-0.2'),
                         lambda v: v['profiles'][0].update(module='Rava.Other'),
                         lambda v: v['profiles'][0].update(extra=True),
                         lambda v: v['profiles'][0]['engines'][0].update(version='0.4.19'),
                         lambda v: v['profiles'].append(v['profiles'][0])]:
            with self.changed_json('stdlib/bridge-dependencies.json', mutation), self.assertRaises(ValueError):
                c.expected_payload(self.root)

    def test_url_profile_identity_is_closed_and_versioned(self):
        for mutation in [lambda v: v['profiles'][1].update(unicode='17.0.0'),
                         lambda v: v['profiles'][1].update(profile='rava-url-0.2'),
                         lambda v: v['profiles'][1].update(module='Rava.Other'),
                         lambda v: v['profiles'][1].update(extra=True),
                         lambda v: v['profiles'][1]['engines'][0].update(version='2.5.9'),
                         lambda v: v['profiles'].pop()]:
            with self.changed_json('stdlib/bridge-dependencies.json', mutation), self.assertRaises(ValueError):
                c.expected_payload(self.root)

    def test_unknown_and_duplicate_fields_fail_at_every_identity_boundary(self):
        mutations = [('stdlib/modules.json', lambda v: v.update(extra=True)),
                     ('stdlib/modules.json', lambda v: v['modules'][0].update(extra=True)),
                     ('stdlib/bridge-sources.json', lambda v: v.update(extra=True)),
                     ('stdlib/bridge-signatures.json', lambda v: v.update(extra=True)),
                     ('stdlib/bridge-signatures.json', lambda v: v['modules'][0].update(extra=True)),
                     ('stdlib/bridge-signatures.json', lambda v: v['modules'][0]['types'][1].update(extra=True)),
                     ('stdlib/bridge-signatures.json', lambda v: v['modules'][0]['types'][0]['cases'][0].update(extra=True)),
                     ('stdlib/bridge-signatures.json', lambda v: v['modules'][0]['operations'][0].update(extra=True)),
                     ('stdlib/bridge-signatures.json', lambda v: v['modules'][0]['operations'][0]['parameters'][0].update(extra=True)),
                     ('stdlib/bridge-signatures.json', lambda v: v['modules'][0]['types'][0].update(extra=True)),
                     ('stdlib/bridge-signatures.json', lambda v: next(t for t in c.signature_module(v, 'Rava.Bytes')['types'] if t['name'] == 'Rava.Bytes.ByteRange')['fields'][0].update(extra=True)),
                     ('stdlib/unicode/inputs.json', lambda v: v['inputs'][0].update(extra=True)),
                     ('stdlib/unicode/inputs.json', lambda v: v.update(dependencies=[])),
                     ('stdlib/bridge-dependencies.json', lambda v: v.update(extra=True)),
                     ('stdlib/bridge-dependencies.json', lambda v: v['dependencies'][0].update(extra=True))]
        for path, mutation in mutations:
            with self.subTest(path=path), self.changed_json(path, mutation):
                with self.assertRaisesRegex(ValueError, 'unknown or missing'):
                    c.expected_payload(self.root)
        for raw in [b'{"schema":1,"schema":1}', b'{"types":[{"name":"A","name":"B"}]}']:
            with self.assertRaisesRegex(ValueError, 'duplicate JSON'):
                c.parse_json(raw)

    def test_path_escape_links_and_special_inputs_are_rejected(self):
        for path in ['', '/absolute', '../outside', 'Rava//String.rava', 'Rava/./String.rava', 'Rava\\String.rava', 'Rava/\0source']:
            with self.subTest(path=path), self.changed_json('stdlib/modules.json', lambda v: v['modules'][0].update(path=path)):
                with self.assertRaises(ValueError):
                    c.expected_payload(self.root)
        source = self.root / 'stdlib/Rava/String.rava'
        original = source.with_suffix('.original')
        source.rename(original)
        try:
            source.symlink_to(original)
            with self.assertRaises(OSError): c.expected_payload(self.root)
            source.unlink()
            os.mkfifo(source)
            with self.assertRaisesRegex(ValueError, 'regular file'): c.expected_payload(self.root)
            source.unlink()
        finally:
            if source.exists() or source.is_symlink(): source.unlink()
            original.rename(source)
        directory = self.root / 'stdlib/Rava'
        original = directory.with_name('Saved')
        directory.rename(original)
        try:
            directory.symlink_to(original, target_is_directory=True)
            with self.assertRaises(OSError): c.expected_payload(self.root)
        finally:
            directory.unlink()
            original.rename(directory)

    def test_module_collisions_dependencies_size_and_schema_limits_fail(self):
        mutations = [lambda v: v.update(schema=True), lambda v: v.update(modules=[]),
                     lambda v: v.update(modules=v['modules'] * 65),
                     lambda v: v['modules'].append(dict(v['modules'][0])),
                     lambda v: v['modules'][0].update(domain='Rava.string'),
                     lambda v: v['modules'][0].update(dependencies=['Rava.Missing']),
                     lambda v: v['modules'][0].update(dependencies=['Rava.String', 'Rava.String'])]
        for mutation in mutations:
            with self.changed_json('stdlib/modules.json', mutation), self.assertRaises(ValueError):
                c.expected_payload(self.root)
        with self.changed('stdlib/Rava/String.rava', lambda b: b' ' * (4 * 1024 * 1024 + 1)):
            with self.assertRaisesRegex(ValueError, 'bounded regular file'): c.expected_payload(self.root)
        with self.changed_json('stdlib/bridge-sources.json', lambda v: v['sources'].append(v['sources'][0].upper())):
            with self.assertRaisesRegex(ValueError, 'duplicate bridge'): c.expected_payload(self.root)

    def test_matrix_requires_every_success_and_empty_case_and_preserves_execution(self):
        rows = c.operation_matrix(self.root)
        self.assertEqual(len({row['operation'] for row in rows}), 43)
        path = 'crates/rava-compiler/tests/fixtures/standard-string.json'
        with self.changed_json(path, lambda v: v['cases'][0].update(kind='unsupported-kind')):
            with self.assertRaisesRegex(ValueError, 'invalid String operation case'): c.operation_matrix(self.root)
        with self.changed_json(path, lambda v: v.update(cases=[r for r in v['cases'] if r['kind'] != 'empty'])):
            with self.assertRaisesRegex(ValueError, 'empty inputs'): c.operation_matrix(self.root)
        with tempfile.TemporaryDirectory() as temporary:
            work = Path(temporary)
            calls = []
            def call(command, **kwargs):
                if len(command) > 2:
                    self.assertTrue(Path(command[2]).is_file())
                calls.append((command, kwargs))
            _, binaries = c.verify_operations(rows, Path('/installed/rava'), work, call, native=True)
            self.assertEqual(len(calls), 3 * len(rows))
            self.assertEqual(len(binaries), len(rows))
            self.assertFalse(list(work.glob('*.rava')))
            # With `settle`, each program is handed over once it has run, and none is kept.
            settled = []
            def settle(binary, output):
                self.assertFalse(binary.with_suffix('.rava').exists())
                settled.append(binary)
            _, binaries = c.verify_operations(rows, Path('/installed/rava'), work, call, native=True,
                                              settle=settle)
            self.assertEqual(binaries, [])
            self.assertEqual(len(settled), len(rows))

    def test_json_failure_diagnostics_are_read_from_stderr(self):
        code = 'import sys; print(\'{"diagnostics":[{"code":"E_STANDARD_LIBRARY"}]}\',file=sys.stderr);sys.exit(1)'
        c.invoke([sys.executable, '-c', code], self.root, os.environ.copy(), success=False, diagnostic='E_STANDARD_LIBRARY')
        with self.assertRaisesRegex(ValueError, 'missing E_OTHER'):
            c.invoke([sys.executable, '-c', code], self.root, os.environ.copy(), success=False, diagnostic='E_OTHER')

    def test_expected_negative_requires_a_normal_positive_exit(self):
        command = [sys.executable, '-c', 'import os,signal;os.kill(os.getpid(),signal.SIGTERM)']
        with self.assertRaisesRegex(ValueError, 'command status differs'):
            c.invoke(command, self.root, os.environ.copy(), success=False)
        with self.assertRaisesRegex(ValueError, 'command status differs'):
            c.invoke([sys.executable, '-c', 'pass'], self.root, os.environ.copy(), success=False)

    def test_timeout_settles_an_owned_term_ignoring_descendant(self):
        def running(pid):
            result = subprocess.run(['ps', '-o', 'stat=', '-p', str(pid)], capture_output=True, text=True)
            return result.returncode == 0 and result.stdout.strip() and not result.stdout.strip().startswith('Z')
        with tempfile.TemporaryDirectory(prefix='rava owned timeout ') as temporary:
            work = Path(temporary)
            ready = work / 'child-ready'
            child = ('import os,signal,time;from pathlib import Path;'
                     'signal.signal(signal.SIGTERM,signal.SIG_IGN);'
                     f'Path({str(ready)!r}).write_text(str(os.getpid()));time.sleep(60)')
            parent = f'import subprocess,sys,time;subprocess.Popen([sys.executable,"-c",{child!r}]);time.sleep(60)'
            original_clock = time.monotonic
            # Trigger the unchanged 60-second deadline only after the owned
            # descendant has installed its TERM handler and published its pid.
            # Real elapsed time still governs the settlement grace period.
            first_clock_read = True
            def expired_after_ready():
                nonlocal first_clock_read
                if first_clock_read:
                    first_clock_read = False
                    return original_clock()
                return original_clock() + (61 if ready.exists() else 0)
            handlers = {number: signal.getsignal(number) for number in (signal.SIGINT, signal.SIGTERM)}
            descendant = None
            try:
                with patch('m06_campaign.time.monotonic', side_effect=expired_after_ready):
                    with self.assertRaisesRegex(TimeoutError, '60 seconds'):
                        c.invoke([sys.executable, '-c', parent], work, os.environ.copy(), success=False)
                descendant = int(ready.read_text())
                deadline = original_clock() + 3
                while running(descendant) and original_clock() < deadline:
                    time.sleep(.01)
                self.assertFalse(running(descendant))
                self.assertEqual(handlers, {number: signal.getsignal(number) for number in handlers})
            finally:
                if descendant is None and ready.exists(): descendant = int(ready.read_text())
                if descendant is not None and running(descendant): os.kill(descendant, signal.SIGKILL)


if __name__ == '__main__':
    unittest.main()
