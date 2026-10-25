"""Mutation tests for the shared E02 qualification evidence boundary."""
import copy
import json
import os
import sys
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

import check_e02 as c

# Every operation the E02 check exercises, which grows with the bundled library.
OPERATION_COUNT = sum(len(names) for names in c.OPERATIONS.values())


class E02Tests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix='rava e02 checker ')
        self.root = Path(self.temporary.name)
        self.fixtures = self.root / 'fixtures'
        self.fixtures.mkdir()
        for path in c.SOURCE_PATHS:
            shutil.copyfile(c.ROOT / 'examples/complete/e02' / path, self.fixtures / path)
        self.case, self.sources = c.load_fixture(self.fixtures)
        self.bundle = 'a' * 64
        self.bridge = 'b' * 64
        self.standard = {domain: (c.ROOT / 'stdlib' / (domain.replace('.', '/') + '.rava')).read_bytes()
                         for domain in c.STANDARD_CLOSURE}
        self.metadata = self.metadata_fixture()

    def tearDown(self):
        self.temporary.cleanup()

    def metadata_fixture(self, version=3):
        # Synthetic checked transport is confined to validator tests. Real
        # qualification always obtains these rows from the supplied compiler.
        inputs = {'toolchain': {'version': 'validator-fixture', 'compiler_digest': 'c' * 64,
                               'catalog_digest': 'd' * 64},
                  'language_profile': 'M06-04-tasks', 'configuration_digest': 'e' * 64,
                  'modules': []}
        if version == 3:
            inputs.update(identity_profile='project-v1', package_graph=None)
        snapshot = c.digest(c.canonical(inputs))
        document = {'schema': 'rava.tooling', 'version': version, 'inputs': inputs,
                    'snapshot': snapshot, 'sources': [], 'operations': [], 'examples': [],
                    'tests': self.discovered(snapshot)}
        all_sources = {'App': self.sources['app.rava'], 'Checks': self.sources['checks.rava'],
                       'Configuration': self.sources['configuration.rava'], **self.standard}
        for domain, source in all_sources.items():
            module = {'origin': 'standard' if domain.startswith('Rava.') else 'project', 'domain': domain}
            if domain.startswith('Rava.'):
                module['bundle_digest'] = self.bundle
            path = domain.replace('.', '/') + '.rava'
            key = c.digest(c.canonical({'module': module, 'path': path}))
            document['sources'].append({'key': key, 'module': module, 'path': path,
                                       'digest': c.digest(source), 'byte_length': len(source)})
            if domain not in c.OPERATIONS and domain not in c.DEPENDENCY_OPERATIONS:
                continue
            # Map each real public declaration's nearest documentation example,
            # retaining byte ranges exactly as the parser's transport does.
            lines = source.splitlines(keepends=True)
            block, example, segments, offset = [], None, [], 0
            for line in lines:
                if line.startswith(b'## @example '):
                    example = line.split()[2].decode()
                    example_mode = line.split()[3].decode()
                    block, segments = [], []
                elif line.startswith(b'## ```rava'):
                    block, segments = [], []
                elif example and (line.startswith(b'## ') or line == b'##\n') and not line.startswith(b'## ```'):
                    raw = line[3:] if line.startswith(b'## ') else line[2:]
                    start = sum(map(len, block))
                    segments.append({'generated_start': start, 'generated_end': start + len(raw),
                                     'original': {'source': key, 'digest': c.digest(source),
                                                  'start': offset + len(line) - len(raw),
                                                  'end': offset + len(line)}})
                    block.append(raw)
                elif line.startswith(b'public def '):
                    name = line.decode().split('public def ', 1)[1].split(' with any ')[0].split('(')[0]
                    symbol = {'snapshot': snapshot, 'key': {'module': module, 'kind': 'function', 'name': [name]}}
                    document['operations'].append({'symbol': symbol, 'completeness': 'complete',
                        'sections': {section: {'state': 'documented', 'text': 'text'} for section in c.SECTIONS},
                        'signature': {'effects': []}})
                    text = b''.join(block).decode()
                    document['examples'].append({'owner': symbol, 'id': example, 'mode': example_mode,
                        'text': text, 'content_digest': c.digest(text.encode()), 'segments': segments})
                    example = None
                offset += len(line)
        return document

    def discovered(self, snapshot):
        return [{'symbol': {'snapshot': snapshot, 'key': {'module': {'origin': 'project', 'domain': 'Checks'},
                 'kind': 'function', 'name': [row['name']]}}, 'result': row['assertion'],
                 'parameters': [], 'effects': []} for row in self.case['tests']]

    def report_fixture(self, engine='native', mode='functions'):
        export = c.digest(c.canonical(self.metadata))
        snapshot = self.metadata['snapshot']
        doc = mode == 'documentation'
        rows = ([{'name': 'positive-settings', 'status': 'passed', 'assertion': 'bool'}]
                if doc else self.case['tests'])
        receipts = []
        for row in rows:
            symbol = {'snapshot': snapshot, 'key': {'module': {'origin': 'project', 'domain': 'Checks'},
                                                   'kind': 'function', 'name': [row['name']]}}
            if doc:
                symbol['key']['module']['domain'] = 'Configuration'
                symbol['key']['name'] = ['settings codec']
            receipts.append({'schema': 'rava.tests', 'version': 1, 'export_digest': export,
                'test': {'owner': symbol, 'example': row['name']} if doc else symbol,
                'engine': engine, 'target': 'aarch64-apple-darwin', 'status': row['status'],
                'assertion': row['status'], 'settlement': 'completed', 'duration_ms': 0,
                'diagnostics': [] if row['status'] == 'passed' else [
                    {'code': 'E_TEST', 'explanation': {'reason': row['reason']}}]})
        return {'schema': 'rava.test-report', 'version': 1, 'export_digest': export,
                'mode': mode, 'status': 'passed' if doc else 'failed', 'diagnostics': [],
                'discovered': [] if doc else self.discovered(snapshot), 'receipts': receipts,
                'examples': [] if not doc else [{'id': 'positive-settings', 'status': 'checked',
                    'owner': receipts[0]['test']['owner'], 'diagnostics': []}]}

    def check_metadata(self, document):
        return c.check_metadata(document, bundle_digest=self.bundle, sources=self.sources,
                                standard_sources=self.standard, local=True)

    def check_report(self, report, mode='functions'):
        return c.check_test_report(report, self.case, 'native', c.digest(c.canonical(self.metadata)),
                                   self.metadata['snapshot'], mode=mode)

    def test_complete_inventory_has_every_agreed_operation_and_input(self):
        self.assertEqual(len(self.case['application']), 8)
        self.assertEqual({row['assertion'] for row in self.case['tests']}, {'bool', 'rule', 'assessment'})
        self.assertEqual({domain: len(names) for domain, names in c.OPERATIONS.items()},
                         {'Rava.Arguments': 4, 'Rava.Codec': 15, 'Rava.Json': 7,
                          'Rava.String': 46})
        self.assertEqual({domain: len(names) for domain, names in c.DEPENDENCY_OPERATIONS.items()},
                         {'Rava.Mathematics': 42})
        self.assertEqual(len(self.check_metadata(self.metadata)), OPERATION_COUNT)
        self.assertIn(b'\xff', [bytes.fromhex(arg) for row in self.case['application'] for arg in row['arguments_hex']])

    def test_dependency_sources_operations_and_example_modes_are_bound(self):
        for part, owner in (('sources', lambda row: row['module']),
                            ('operations', lambda row: row['symbol']['key']['module']),
                            ('examples', lambda row: row['owner']['key']['module'])):
            document = copy.deepcopy(self.metadata)
            row = next(row for row in document[part] if owner(row)['domain'] == 'Rava.Mathematics')
            document[part].remove(row)
            with self.subTest(part=part), self.assertRaises(ValueError):
                self.check_metadata(document)
        document = copy.deepcopy(self.metadata)
        example = next(row for row in document['examples']
                       if row['owner']['key']['module']['domain'] == 'Rava.Mathematics')
        example['mode'] = 'test'
        with self.assertRaisesRegex(ValueError, 'example incomplete or disconnected'):
            self.check_metadata(document)

    def test_case_manifest_rejects_missing_duplicate_and_reordered_inputs(self):
        for change in (lambda v: v['application'].pop(),
                       lambda v: v['application'].append(v['application'][0]),
                       lambda v: v['application'].reverse(),
                       lambda v: v['tests'].pop(),
                       lambda v: v['tests'][0].update(assertion='outcome'),
                       lambda v: v.update(extra=True)):
            value = copy.deepcopy(self.case)
            change(value)
            (self.fixtures / 'cases.json').write_bytes(c.canonical(value))
            with self.assertRaises(ValueError):
                c.load_fixture(self.fixtures)

    def test_raw_argument_encodings_are_exact_and_cannot_smuggle_nul(self):
        for argument in ('0', 'GG', 'FF', '00'):
            value = copy.deepcopy(self.case)
            value['application'][0]['arguments_hex'] = [argument]
            (self.fixtures / 'cases.json').write_bytes(c.canonical(value))
            with self.assertRaisesRegex(ValueError, 'argument bytes'):
                c.load_fixture(self.fixtures)

    def test_fixture_sources_refuse_symlinks(self):
        source = self.fixtures / 'app.rava'
        source.unlink()
        source.symlink_to(c.ROOT / 'examples/complete/e02/app.rava')
        with self.assertRaises(OSError):
            c.load_fixture(self.fixtures)

    def test_metadata_rejects_missing_operations_and_incomplete_sections(self):
        for change in (lambda d: d['operations'].pop(),
                       lambda d: d['operations'].append(d['operations'][0]),
                       lambda d: d['operations'][0].update(completeness='incomplete'),
                       lambda d: d['operations'][0]['sections'].pop('cost'),
                       lambda d: d['operations'][0]['sections']['cost'].update(state='missing'),
                       lambda d: d['operations'][0]['signature'].update(effects=['io'])):
            document = copy.deepcopy(self.metadata)
            change(document)
            with self.assertRaises(ValueError):
                self.check_metadata(document)

    def test_metadata_accepts_strict_legacy_and_current_project_profiles(self):
        for version in (1, 3):
            with self.subTest(version=version):
                document = self.metadata_fixture(version)
                self.assertEqual(len(self.check_metadata(document)), OPERATION_COUNT)
                document['tests'] = None
                self.assertEqual(len(c.check_metadata(document, bundle_digest=self.bundle,
                    sources=self.sources, standard_sources=self.standard, local=False)), OPERATION_COUNT)

    def test_metadata_rejects_unsupported_versions_and_mixed_input_fields(self):
        for version in (None, True, False, 0, 2, 4, '3', 3.0):
            document = copy.deepcopy(self.metadata)
            document['version'] = version
            with self.subTest(version=version), self.assertRaises(ValueError):
                self.check_metadata(document)
        for version in (1, 3):
            changes = [lambda i: i.update(extra=True), lambda i: i.pop('modules')]
            if version == 1:
                changes += [lambda i: i.update(identity_profile='project-v1'),
                            lambda i: i.update(package_graph=None)]
            else:
                changes += [lambda i: i.pop('identity_profile'),
                            lambda i: i.pop('package_graph'),
                            lambda i: i.update(identity_profile='resolved-v2'),
                            lambda i: i.update(identity_profile=None),
                            lambda i: i.update(package_graph={}),
                            lambda i: i.update(package_graph=[]),
                            lambda i: i.update(package_graph=False)]
            for index, change in enumerate(changes):
                document = self.metadata_fixture(version)
                change(document['inputs'])
                # Bind the changed inputs so profile rejection is independent
                # of the existing snapshot integrity check.
                document['snapshot'] = c.digest(c.canonical(document['inputs']))
                with self.subTest(version=version, change=index), self.assertRaisesRegex(
                        ValueError, 'identity fields|identity profile or package graph'):
                    self.check_metadata(document)

    def test_metadata_snapshot_binds_both_accepted_input_shapes(self):
        for version in (1, 3):
            document = self.metadata_fixture(version)
            document['inputs']['configuration_digest'] = 'f' * 64
            with self.subTest(version=version), self.assertRaisesRegex(ValueError, 'snapshot'):
                self.check_metadata(document)

    def test_metadata_rejects_stale_sources_snapshot_and_bundle(self):
        for change in (lambda d: d['inputs'].update(changed=True),
                       lambda d: d['sources'][0].update(digest='0' * 64),
                       lambda d: d['sources'].pop(),
                       lambda d: d['sources'][3]['module'].update(bundle_digest='0' * 64),
                       lambda d: d['operations'][0]['symbol'].update(snapshot='0' * 64)):
            document = copy.deepcopy(self.metadata)
            change(document)
            with self.assertRaises(ValueError):
                self.check_metadata(document)

    def test_metadata_examples_require_exact_original_byte_segments(self):
        for change in (lambda d: d['examples'].pop(),
                       lambda d: d['examples'][0].update(mode='check'),
                       lambda d: d['examples'][0]['segments'].pop(),
                       lambda d: d['examples'][0]['segments'][0]['original'].update(start=0),
                       lambda d: d['examples'][0].update(text='def main() ret Bool = true\n')):
            document = copy.deepcopy(self.metadata)
            change(document)
            with self.assertRaises(ValueError):
                self.check_metadata(document)

    def test_receipts_include_exact_deliberate_failures_and_successes(self):
        rows = self.check_report(self.report_fixture())
        self.assertEqual([r['status'] for r in rows].count('failed'), 2)
        docs = self.check_report(self.report_fixture(mode='documentation'), 'documentation')
        self.assertEqual([r['name'] for r in docs], ['positive-settings'])

    def test_failed_suite_cannot_hide_a_fault_skip_or_unsettled_child(self):
        for change in (lambda r: r['receipts'].pop(),
                       lambda r: r['receipts'].append(r['receipts'][0]),
                       lambda r: r['receipts'][0].update(status='skipped'),
                       lambda r: r['receipts'][0].update(settlement='unknown'),
                       lambda r: r['receipts'][0].update(assertion='not_observed'),
                       lambda r: r['receipts'][4]['diagnostics'][0]['explanation'].update(reason='test.protocol'),
                       lambda r: r.update(status='passed')):
            report = self.report_fixture()
            change(report)
            with self.assertRaises(ValueError):
                self.check_report(report)

    def test_receipts_reject_other_engine_owner_export_and_snapshot(self):
        for change in (lambda r: r['receipts'][0].update(engine='reference'),
                       lambda r: r['receipts'][0].update(export_digest='0' * 64),
                       lambda r: r['receipts'][0]['test'].update(snapshot='0' * 64),
                       lambda r: r['receipts'][0]['test']['key']['module'].update(domain='Other'),
                       lambda r: r['discovered'][0].update(result='outcome')):
            report = self.report_fixture()
            change(report)
            with self.assertRaises(ValueError):
                self.check_report(report)

    def test_documentation_checks_require_checked_receipts_without_skips(self):
        for change in (lambda r: r['receipts'].clear(),
                       lambda r: r['examples'][0].update(status='illustrative'),
                       lambda r: r['examples'][0].update(status='failed'),
                       lambda r: r['examples'][0].update(diagnostics=[{'code': 'E_TEST'}])):
            report = self.report_fixture(mode='documentation')
            change(report)
            with self.assertRaises(ValueError):
                self.check_report(report, 'documentation')

    def summary_fixture(self):
        native = {'bytes': 17, 'sha256': 'c' * 64}
        operations = [{'module': domain, 'name': name, 'example': name.replace(' ', '-'),
                       'source_sha256': 'd' * 64, 'engines': list(c.ENGINES),
                       'output': 'true\n', 'native': native}
                      for domain, names in c.OPERATIONS.items() for name in names]
        tests = []
        for engine in c.ENGINES:
            for row in self.case['tests']:
                tests.append({**row, 'engine': engine, 'reason': row.get('reason'),
                              'target': 'aarch64-test', 'export_digest': 'e' * 64})
        labels = ['init', 'init-check', 'init-reference', 'init-build', 'init-native',
                  'application-check', 'application-lock', 'application-locked-check',
                  'documentation', 'explain-metadata', 'test-list', 'tests-reference',
                  'tests-native', 'doc-tests-reference', 'doc-tests-native',
                  'application-build', 'application-run', 'format-check']
        labels += ['application-' + row['name'] + '-' + engine
                   for row in self.case['application'] for engine in c.ENGINES]
        labels += ['format-reference-' + row['name'] for row in self.case['application']]
        labels += [prefix + name for name in ('app.rava', 'configuration.rava', 'checks.rava')
                   for prefix in ('format-', 'format-idempotent-')]
        labels += [f'operation-{i}-{stage}' for i in range(OPERATION_COUNT)
                   for stage in ('reference', 'build', 'native', 'without-sources')]
        report = {'schema': 'rava.e02-qualification', 'version': 1, 'status': 'passed',
            'scope': c.SCOPE, 'init_sources': c.source_inventory(c.starter_sources()),
            'engines': list(c.ENGINES), 'pair': {'compiler': native, 'runtime': native},
            'identity': {'bundle_digest': self.bundle, 'bridge_digest': self.bridge},
            'fixture_sources': c.source_inventory(self.sources),
            'application': [{**row, 'engine': engine, 'stdout_sha256': c.digest(row['output'].encode())}
                            for row in self.case['application'] for engine in c.ENGINES],
            'tests': tests, 'documentation_tests': [
                {'name': 'positive-settings', 'engine': engine, 'assertion': 'bool', 'status': 'passed',
                 'reason': None, 'target': 'aarch64-test', 'export_digest': 'e' * 64} for engine in c.ENGINES],
            'operations': operations, 'commands': [
                {'label': label, 'expected_exit': 1 if label in ('tests-reference', 'tests-native') else 0,
                 'stdout_bytes': 0, 'stdout_sha256': c.digest(b'')} for label in labels],
            'metadata': {'snapshot': 'e' * 64, 'export_digest': 'e' * 64}, 'lock_sha256': 'f' * 64,
            'init_native': native, 'application_native': native,
            'source_removed_native': 'pending-caller-recheck'}
        return report

    def check_summary(self, report, **kwargs):
        return c.validate_report(report, compiler_sha256='c' * 64, runtime_sha256='c' * 64,
            bundle_digest=self.bundle, bridge_digest=self.bridge, fixture_root=self.fixtures, **kwargs)

    def test_parent_report_validator_requires_every_engine_row_and_command(self):
        self.check_summary(self.summary_fixture())
        for field in ('application', 'tests', 'documentation_tests', 'operations', 'commands'):
            for duplicate in (False, True):
                report = self.summary_fixture()
                if duplicate:
                    report[field].append(report[field][0])
                else:
                    report[field].pop()
                with self.subTest(field=field, duplicate=duplicate), self.assertRaises(ValueError):
                    self.check_summary(report)
        report = self.summary_fixture()
        report['fixture_sources'][0]['sha256'] = '0' * 64
        with self.assertRaisesRegex(ValueError, 'source or artifact'):
            self.check_summary(report)

    def test_each_operation_program_runs_without_sources_once_built(self):
        report = self.summary_fixture()
        report['commands'] = [row for row in report['commands']
                              if row['label'] != 'operation-0-without-sources']
        with self.assertRaisesRegex(ValueError, 'inventory'):
            self.check_summary(report)

    def test_final_report_requires_exact_source_removed_native_arguments_and_outputs(self):
        report = self.summary_fixture()
        with self.assertRaisesRegex(ValueError, 'source-removed'):
            self.check_summary(report, require_source_removed=True)
        results = [{'binary_sha256': 'c' * 64, 'arguments_hex': [], 'stdout_sha256': c.digest(b'50\n')}]
        results += [{'binary_sha256': 'c' * 64, 'arguments_hex': ['2d2d', *row['arguments_hex']],
                     'stdout_sha256': c.digest(row['output'].encode())} for row in self.case['application']]
        report['source_removed_native'] = {'status': 'passed', 'cases': len(results), 'results': results}
        self.check_summary(report, require_source_removed=True)
        for change in (lambda r: r['results'].pop(),
                       lambda r: r['results'][2].update(arguments_hex=['3f']),
                       lambda r: r['results'][0].update(stdout_sha256='0' * 64),
                       lambda r: r['results'][0].update(binary_sha256='0' * 64)):
            mutated = copy.deepcopy(report)
            change(mutated['source_removed_native'])
            with self.assertRaisesRegex(ValueError, 'source-removed'):
                self.check_summary(mutated, require_source_removed=True)

    def test_summary_rejects_bool_numbers_unknown_fields_scope_and_starter_drift(self):
        for change in (lambda r: r.update(version=True), lambda r: r.update(extra=True),
                       lambda r: r.update(scope=['E02-17']),
                       lambda r: r['init_sources'][0].update(sha256='0' * 64),
                       lambda r: r['pair'].update(extra={}),
                       lambda r: r['pair']['compiler'].update(bytes=True),
                       lambda r: r['operations'][0]['native'].update(bytes=True),
                       lambda r: r['commands'][0].update(stdout_bytes=True),
                       lambda r: r['commands'][0].update(expected_exit=False),
                       lambda r: r['commands'][0].update(extra=True),
                       lambda r: r['tests'][0].update(extra=True),
                       lambda r: r['metadata'].update(extra=True)):
            report = self.summary_fixture()
            change(report)
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.check_summary(report)

    def test_metadata_and_test_discovery_reject_bool_versions_and_stale_symbols(self):
        document = copy.deepcopy(self.metadata)
        document['version'] = True
        with self.assertRaises(ValueError):
            self.check_metadata(document)
        for change in (lambda r: r.update(version=True),
                       lambda r: r['receipts'][0].update(version=True),
                       lambda r: r['discovered'][0]['symbol'].update(snapshot='0' * 64)):
            report = self.report_fixture()
            change(report)
            with self.assertRaises(ValueError):
                self.check_report(report)

    def runner(self):
        logs = self.root / 'logs'
        logs.mkdir(exist_ok=True)
        return c.CommandRunner(self.root, dict(os.environ), logs)

    def test_process_callback_keeps_stdout_for_exact_positive_expected_exit(self):
        runner = self.runner()
        command = [sys.executable, '-c', 'import sys,json; print(json.dumps(dict(status="failed"))); sys.exit(1)']
        self.assertEqual(json.loads(runner(command, expected_exit=1)), {'status': 'failed'})
        self.assertEqual(runner.rows[0]['exit_code'], 1)
        self.assertEqual(runner.rows[0]['expected_exit'], 1)
        self.assertEqual((Path(runner.rows[0]['log']) / 'stderr.log').read_bytes(), b'')

    def test_process_callback_rejects_signal_stderr_and_wrong_positive_exit(self):
        runner = self.runner()
        for program in ('import os,signal; os.kill(os.getpid(),signal.SIGTERM)',
                        'import sys; print("noise", file=sys.stderr); sys.exit(1)',
                        'import sys; sys.exit(2)', 'pass'):
            with self.subTest(program=program), self.assertRaises((ValueError, c.ProcessFailure)):
                runner([sys.executable, '-c', program], expected_exit=1)

    def test_process_callback_log_overflow_cannot_count_as_expected_rejection(self):
        runner = self.runner()
        with patch.object(c, 'COMMAND_LOG_LIMIT', 16), self.assertRaises(c.ProcessFailure):
            runner([sys.executable, '-c', 'import sys; print("x"*100); sys.exit(1)'], expected_exit=1)


if __name__ == '__main__':
    unittest.main()
