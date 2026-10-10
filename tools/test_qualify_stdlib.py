"""Qualification rejects stale, partial, mismatched or interrupted evidence."""
import copy
import hashlib
import io
import json
import os
from pathlib import Path
import signal
import tarfile
import tempfile
import time
import unittest
from types import SimpleNamespace

import check_e02 as e02
import test_check_e02 as e02_tests
from unittest.mock import patch

import qualify_stdlib as q
import docker_service_qualification as docker
from complete_programs import MEETING_CASES
from docker_service_qualification import validate_driver_report
from qualify_service_workflows import gate_counts


class QualificationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.volume = self.root.resolve() / 'qualification'
        self.volume.mkdir()
        self.volume_name = 'rava-qualification-' + 'a' * 32
        for context in (patch.object(docker, 'CONTAINER_QUALIFICATION', self.volume),
                        patch.dict(os.environ, {'RAVA_QUALIFICATION_VOLUME': self.volume_name})):
            context.start()
            self.addCleanup(context.stop)

    def write_process_logs(self, directory, rows, names):
        outputs = {e02.digest(data): data for data in
                   [b'', b'true\n', b'50\n', b'frames', *[f'{number}\n'.encode() for number in range(-8, 9)]]}
        for row, name in zip(rows, names):
            path = directory / name
            path.mkdir(parents=True)
            row['log'] = str(path)
            (path / 'stdout.log').write_bytes(outputs[row['stdout_sha256']])
            (path / 'stderr.log').write_bytes(b'')
            process = {key: value for key, value in row.items()
                       if key not in ('expected_exit', 'expected_success', 'label')}
            (path / 'process.json').write_text(json.dumps(process))

    def e02_fixture(self, artifacts, identity, *, processes=False):
        fixture_root = self.root / 'examples/complete/e02'
        fixture_root.mkdir(parents=True, exist_ok=True)
        for path in e02.SOURCE_PATHS:
            (fixture_root / path).write_bytes((e02.ROOT / 'examples/complete/e02' / path).read_bytes())
        case, sources = e02.load_fixture(fixture_root)
        owner = SimpleNamespace(case=case, sources=sources,
                                bundle=identity['bundle_digest'], bridge=identity['bridge_digest'])
        report = e02_tests.E02Tests.summary_fixture(owner)
        for row in report['tests'] + report['documentation_tests']:
            row['target'] = 'aarch64-unknown-linux-gnu'
        report['pair'] = {key: {field: artifacts[name][field] for field in ('sha256', 'bytes')}
                          for key, name in (('compiler', 'rava'), ('runtime', 'librava_runtime.a'))}
        results = [{'binary_sha256': report['init_native']['sha256'], 'arguments_hex': [],
                    'stdout_sha256': e02.digest(b'50\n')}]
        results += [{'binary_sha256': report['application_native']['sha256'],
                     'arguments_hex': ['2d2d', *row['arguments_hex']],
                     'stdout_sha256': e02.digest(row['output'].encode())} for row in case['application']]
        results += [{'binary_sha256': row['native']['sha256'], 'arguments_hex': [],
                     'stdout_sha256': e02.digest(b'true\n')} for row in report['operations']]
        report['source_removed_native'] = {'status': 'passed', 'cases': len(results), 'results': results}
        if processes:
            rows = [{'expected_exit': 0, 'stdout_sha256': e02.digest(b'')} for _ in range(3)]
            rows += [{key: row[key] for key in ('expected_exit', 'stdout_sha256')} for row in report['commands']]
            rows += [{'expected_exit': 0, 'stdout_sha256': row['stdout_sha256'],
                      'command': ['/native', *[os.fsdecode(bytes.fromhex(arg)) for arg in row['arguments_hex']]]}
                     for row in results]
            for row in rows:
                code = row['expected_exit']
                row.update(status='failed' if code else 'passed', exit_code=code, elapsed_ns=1,
                           peak_rss_bytes=1, user_cpu_ns=1, system_cpu_ns=1, memory_method='fixture', log='/fixture')
                row.setdefault('command', ['/fixture'])
                if code: row['error'] = 'process exited 1'
            report['processes'] = rows
        return report

    def report_fixture(self):
        artifacts = {name: {'sha256': '1' * 64, 'bytes': 17} for name in (*q.ARTIFACTS, 'zed_rava.wasm')}
        successful = {'success': True, 'counts': {'passed': 2, 'failed': 0, 'skipped': 0},
                      'results': [{'status': 'passed'}, {'status': 'passed'}],
                      'compiler': {'sha256': '1' * 64}, 'runtime': {'sha256': '1' * 64}}
        reports = {name: copy.deepcopy(successful) for name in
                   ('native_reference', 'package', 'resources', 'typed_properties', 'query_schedules')}
        rows = [{'status': 'passed', 'program': 'meeting-delivery', 'case': case, 'engine': engine}
                for case in MEETING_CASES for engine in ('reference', 'native')]
        rows += [{'status': 'passed', 'program': name} for name in q.COMPLETE_PROGRAMS if name != 'meeting-delivery']
        reports['complete_programs'] = {'status': 'passed', 'programs': list(q.COMPLETE_PROGRAMS),
            'counts': {'programs': len(q.COMPLETE_PROGRAMS), 'passed': len(rows), 'failed': 0, 'skipped': 0},
            'results': rows, 'compiler_sha256': '1' * 64, 'runtime_sha256': '1' * 64}
        queries = self.root / 'queries'
        queries.mkdir(exist_ok=True)
        for name in ('highlights', 'runnables'):
            (queries / (name + '.scm')).touch()
        names = ['conventional-corpus', 'maintained-corpus', 'isolated-shipping-manifest',
                 'main-runnable', 'helper-not-runnable', 'embedded-formats', 'extension-format',
                 'manifest-and-launcher-tests', 'wasi-extension', 'extension-artifact-location',
                 'highlights', 'runnables']
        reports['editor'] = {'status': 'passed', 'checks': [{'check': n, 'exit_code': 0} for n in names],
                             'source_files': 1, 'query_families': 2, 'wasm': {'sha256': '1' * 64}}
        reports['stdlib'] = {'status': 'passed', 'operations': 16, 'operation_cases': 16,
                              'checks': 48, 'engines': ['reference', 'native'],
                              'bundle_digest': '2' * 64, 'bridge_digest': '3' * 64}
        identity = {'bundle_digest': '2' * 64, 'bridge_digest': '3' * 64}
        reports['e02'] = self.e02_fixture(artifacts, identity, processes=True)
        matrix = [{'operation': str(i)} for i in range(16)]
        return reports, artifacts, identity, queries, matrix

    def validate(self, reports, artifacts, identity, queries, matrix):
        with patch.object(q, 'inventory', return_value=([self.root / 'a.rava'], queries)), \
                patch.object(q, 'operation_matrix', return_value=matrix):
            return q.validate_reports(self.root, reports, artifacts, identity)

    def test_actual_counts_and_current_matrix_are_retained(self):
        counts = self.validate(*self.report_fixture())
        self.assertEqual(counts['native_reference']['passed'], 2)
        self.assertEqual(counts['complete_programs']['programs'], len(q.COMPLETE_PROGRAMS))
        self.assertEqual(counts['workflows']['executions'], len(MEETING_CASES) * 2)
        self.assertEqual(counts['stdlib']['operation_cases'], 16)
        self.assertEqual(counts['e02']['application_executions'], 16)
        self.assertEqual(counts['e02']['operations'], e02_tests.OPERATION_COUNT)
        self.assertEqual(counts['e02']['source_removed_native'], 9 + e02_tests.OPERATION_COUNT)
        self.assertEqual(counts['e02']['expected_assertion_failures'], 4)

    def test_each_required_stage_rejects_missing_or_partial_evidence(self):
        args = self.report_fixture()
        for stage in q.REPORTS:
            altered = copy.deepcopy(args[0])
            altered.pop(stage)
            with self.subTest(stage=stage), self.assertRaises((KeyError, ValueError)):
                self.validate(altered, *args[1:])

    def test_truncated_complete_program_inventory_and_editor_checks_reject(self):
        args = self.report_fixture()
        altered = copy.deepcopy(args[0])
        complete = altered['complete_programs']
        complete['programs'] = ['meeting-delivery']
        complete['results'] = [row for row in complete['results'] if row['program'] == 'meeting-delivery']
        complete['counts'].update(programs=1, passed=len(complete['results']))
        with self.assertRaises(ValueError): self.validate(altered, *args[1:])
        altered = copy.deepcopy(args[0])
        altered['editor']['checks'] = [row for row in altered['editor']['checks'] if row['check'] != 'main-runnable']
        with self.assertRaises(ValueError): self.validate(altered, *args[1:])
        for stage in ('native_reference', 'package', 'resources', 'complete_programs', 'typed_properties', 'query_schedules'):
            altered = copy.deepcopy(args[0])
            altered[stage]['results'].pop()
            with self.subTest(stage=stage), self.assertRaises(ValueError):
                self.validate(altered, *args[1:])

    def test_every_failure_skip_pending_or_false_count_rejects(self):
        report = self.report_fixture()[0]['native_reference']
        for key, value in [('passed', True), ('passed', 0), ('passed', 3), ('failed', 1), ('skipped', 1), ('pending', 1)]:
            altered = copy.deepcopy(report)
            altered['counts'][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                q.successful_counts(altered)

    def test_artifact_pair_wasi_and_bundle_mismatches_reject(self):
        args = self.report_fixture()
        for stage, field in [('native_reference', 'compiler'), ('package', 'runtime'), ('editor', 'wasm')]:
            altered = copy.deepcopy(args[0])
            altered[stage][field]['sha256'] = 'f' * 64
            with self.subTest(stage=stage), self.assertRaises(ValueError):
                self.validate(altered, *args[1:])
        for key in ('bundle_digest', 'bridge_digest'):
            altered = copy.deepcopy(args[0])
            altered['stdlib'][key] = 'f' * 64
            with self.assertRaises(ValueError):
                self.validate(altered, *args[1:])

    def test_every_operation_and_both_engines_are_required(self):
        args = self.report_fixture()
        for key, value in [('operations', 15), ('operation_cases', 15), ('engines', ['reference']), ('checks', 0)]:
            altered = copy.deepcopy(args[0])
            altered['stdlib'][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.validate(altered, *args[1:])

    def test_e02_debug_stage_rejects_wrong_pair_schema_fixtures_and_partial_results(self):
        args = self.report_fixture()
        mutations = [lambda r: r.pop('processes'), lambda r: r['processes'].pop(),
                     lambda r: r.update(version=True), lambda r: r.update(scope=[]),
                     lambda r: r['pair']['compiler'].update(sha256='f' * 64),
                     lambda r: r['pair']['runtime'].update(bytes=18),
                     lambda r: r['identity'].update(bridge_digest='f' * 64),
                     lambda r: r['fixture_sources'][0].update(sha256='f' * 64),
                     lambda r: r['init_sources'].pop(),
                     lambda r: r['source_removed_native']['results'].pop(),
                     lambda r: r['source_removed_native']['results'][2].update(arguments_hex=['3f']),
                     lambda r: r.update(source_removed_native='pending-caller-recheck')]
        mutations += [lambda r, field=field: r[field].pop() for field in
                      ('application', 'tests', 'documentation_tests', 'operations', 'commands')]
        for index, mutate in enumerate(mutations):
            reports = copy.deepcopy(args[0])
            mutate(reports['e02'])
            with self.subTest(index=index), self.assertRaises(ValueError):
                self.validate(reports, *args[1:])

    def test_source_inventory_bytes_and_paths_are_exact(self):
        source = self.root / 'source.rava'
        source.write_text('return 42')
        manifest = {'commit': 'a' * 40, 'files': {'source.rava': q.sha(source)}}
        self.assertEqual(q.check_source(self.root, manifest), 1)
        for name in ('../escape', '/absolute', 'a//b', 'a/./b'):
            bad = {'commit': 'a' * 40, 'files': {name: 'a' * 64}}
            with self.assertRaises(ValueError): q.check_source(self.root, bad)
        (self.root / 'extra.rava').write_text('extra')
        with self.assertRaises(ValueError): q.check_source(self.root, manifest)
        (self.root / 'extra.rava').unlink()
        source.write_text('return 43')
        with self.assertRaises(ValueError): q.check_source(self.root, manifest)

    def test_prior_report_is_retained_and_cannot_supply_new_evidence(self):
        gate = self.root / 'target/qualification'
        gate.mkdir(parents=True)
        (gate / 'stdlib.json').write_text('{"status":"passed"}')
        out = self.root / 'output'
        out.mkdir()
        q.preserve_prior_reports(self.root, out)
        self.assertFalse((gate / 'stdlib.json').exists())
        self.assertEqual((out / 'prior-reports/stdlib.json').read_text(), '{"status":"passed"}')

    def test_build_directory_lock_serializes_drivers(self):
        with q.build_lock(self.root / 'target'):
            with self.assertRaises(ValueError):
                with q.build_lock(self.root / 'target'): pass
        with q.build_lock(self.root / 'target'): pass

    def test_gate_counts_use_measured_json_counts_without_historical_literals(self):
        log = ('test result: ok. 10 passed\nDoc-tests x\ntest result: ok. 1 passed\n'
               'Ran 4 tests\nRust, Python, specification, and native source verification completed.')
        measured = {'native_reference_smoke': 7, 'package_smoke': 8, 'M05_resource_smoke': 9}
        result = gate_counts(log, measured)
        self.assertEqual(result, {'rust': 10, 'documentation': 1, 'python': 4, **measured})
        with self.assertRaises(ValueError): gate_counts(log, {**measured, 'package_smoke': 0})
        with self.assertRaises(ValueError): gate_counts(log.replace('completed.', 'pending.'), measured)

    def test_interrupted_gate_and_final_source_mutation_are_retained(self):
        (self.root / 'rust-toolchain.toml').write_text('[toolchain]\nchannel = "1.96.0"\n')
        source = self.root / 'source.json'
        source.write_text(json.dumps({'commit': 'a' * 40, 'files': {'file': 'b' * 64}}))
        def command(args, _root, _env):
            if args[0] == 'rustup': return '1.96.0-aarch64-apple-darwin (active)\n'
            if args[0] == 'rustc': return 'release: 1.96.0\nhost: aarch64-apple-darwin\n'
            return 'tool version\n'
        def interrupted(_cmd, log, _root, _env, _timeout, scope):
            log.write_text('partial gate log\n')
            row = {'expected_exit': 0, 'status': 'failed', 'exit_code': 1,
                   'stdout_sha256': e02.digest(b''), 'error': 'process exited 1'}
            directory = self.root / 'target/qualification/e02-processes-interrupted'
            self.write_process_logs(directory, [row], ['0000'])
            (directory / '0000/stderr.log').write_bytes(b'original compile failure')
            (self.root / 'target/qualification/e02.json').write_text(json.dumps(
                {'status': 'failed', 'processes': [row]}))
            scope.cancel()
            return -15, True
        out = self.root / 'target/run'
        with patch.object(q, 'check_source', side_effect=[2, ValueError('source changed')]), \
                patch.object(q, 'text_command', side_effect=command), \
                patch.object(q, 'execute_process', side_effect=interrupted):
            self.assertEqual(q.qualification(self.root, source, out, self.root / 'target', 10), 1)
        result = json.loads((out / 'run.json').read_text())
        self.assertEqual(result['status'], 'failed')
        self.assertTrue(result['interrupted'])
        self.assertEqual(result['source_error'], 'source changed')
        self.assertEqual(result['e02_process_logs']['files'], 3)
        retained = out / 'e02-processes/0000/stderr.log'
        self.assertEqual(retained.read_bytes(), b'original compile failure')
        self.assertEqual(result['records']['e02-processes/0000/stderr.log'], q.sha(retained))
        self.assertEqual((out / 'verify.log').read_text(), 'partial gate log\n')

    def test_gate_uses_unique_volume_temporary_directories_and_retains_evidence(self):
        root, output = self.root / 'workspace', self.root / 'out'
        (root / 'target').mkdir(parents=True)
        (root / 'target/qualification').symlink_to(self.volume, target_is_directory=True)
        (root / 'rust-toolchain.toml').write_text('[toolchain]\nchannel = "1.96.0"\n')
        source = self.root / 'source.json'
        source.write_text(json.dumps({'commit': 'a' * 40, 'files': {'file': 'b' * 64}}))
        prior = '{"status":"old"}'
        (self.volume / 'stdlib.json').write_text(prior)
        def command(args, _root, _env):
            if args[0] == 'rustup': return '1.96.0-aarch64-unknown-linux-gnu (active)\n'
            if args[0] == 'rustc': return 'release: 1.96.0\nhost: aarch64-unknown-linux-gnu\n'
            return 'tool version\n'
        execute = q.execute_process
        child = ('import json, os, sys, tempfile\nfrom pathlib import Path\n'
                 'with tempfile.TemporaryDirectory() as folder:\n'
                 ' Path(folder, "probe").write_text("owned")\n'
                 ' print(json.dumps({"temporary": tempfile.gettempdir(), "probe": folder}), flush=True)\n'
                 'Path("target/qualification/stdlib.json").write_text("{\\"status\\":\\"partial\\"}")\n'
                 'sys.exit(1)\n')
        def gate(_args, log, selected_root, env, timeout, scope):
            self.assertEqual(Path(env['TMPDIR']).resolve().parent, self.volume)
            return execute([q.sys.executable, '-B', '-c', child], log, selected_root, env, timeout, scope)
        selected = []
        for index in range(2):
            out = output / str(index)
            attributes = {}
            with patch.object(q, 'check_source', return_value=2), \
                    patch.object(q, 'text_command', side_effect=command), \
                    patch.object(q.os, 'setxattr', create=True, side_effect=lambda _fd, name, value: attributes.update({name: value})), \
                    patch.object(q.os, 'getxattr', create=True, side_effect=lambda _fd, name: attributes[name]), \
                    patch.object(q, 'execute_process', side_effect=gate):
                self.assertEqual(q.qualification(root, source, out, root / 'target', 10), 1)
            record = json.loads((out / 'run.json').read_text())
            temporary = Path(record['environment']['TMPDIR'])
            selected.append(temporary)
            self.assertEqual(temporary.parent, root / 'target/qualification')
            self.assertTrue(temporary.is_dir())
            self.assertEqual(Path(record['temporary_filesystem']['path']).parent, temporary)
            self.assertEqual(record['temporary_filesystem']['device'], self.volume.stat().st_dev)
            self.assertFalse((out / 'temporary').exists())
            observed = json.loads((out / 'verify.log').read_text())
            self.assertEqual(Path(observed['temporary']).resolve(), temporary.resolve())
            self.assertEqual(Path(observed['probe']).parent.resolve(), temporary.resolve())
            self.assertFalse(Path(observed['probe']).exists())
            self.assertEqual((out / 'prior-reports/stdlib.json').read_text(), prior)
            prior = '{"status":"partial"}'
            self.assertEqual((out / 'stdlib.json').read_text(), prior)
            self.assertEqual(record['records']['stdlib.json'], q.sha(out / 'stdlib.json'))
            self.assertEqual(record['source_files_final'], 2)
        self.assertNotEqual(*selected)

    def test_linux_temporary_probe_matches_xattr_acl_and_removes_only_probe(self):
        sentinel = self.volume / 'keep'
        sentinel.write_bytes(b'evidence')
        attributes = {}
        def set_attribute(descriptor, name, value):
            self.assertEqual(os.fstat(descriptor).st_dev, self.volume.stat().st_dev)
            attributes[name] = value
        with patch.object(q.os, 'setxattr', create=True, side_effect=set_attribute), \
                patch.object(q.os, 'getxattr', create=True, side_effect=lambda _fd, name: attributes[name]):
            record = q.probe_linux_temporary_filesystem(self.volume)
        self.assertEqual(attributes['user.rava.review'], b'preserved metadata')
        self.assertEqual(attributes['system.posix_acl_access'].hex(),
                         '0200000001000600ffffffff020004003930000004000400ffffffff'
                         '10000400ffffffff20000000ffffffff')
        self.assertEqual(Path(record['path']).parent, self.volume)
        self.assertFalse(Path(record['path']).exists())
        self.assertEqual(record['device'], self.volume.stat().st_dev)
        self.assertEqual((record['user_xattr'], record['posix_acl']), ('passed', 'passed'))
        self.assertEqual(sentinel.read_bytes(), b'evidence')

    def test_linux_temporary_probe_failure_prevents_gate_launch(self):
        (self.root / 'rust-toolchain.toml').write_text('[toolchain]\nchannel = "1.96.0"\n')
        source = self.root / 'source.json'
        source.write_text(json.dumps({'commit': 'a' * 40, 'files': {'file': 'b' * 64}}))
        def command(args, _root, _env):
            if args[0] == 'rustup': return '1.96.0-aarch64-unknown-linux-gnu (active)\n'
            if args[0] == 'rustc': return 'release: 1.96.0\nhost: aarch64-unknown-linux-gnu\n'
            return 'tool version\n'
        for index, rejected in enumerate(('user.rava.review', 'system.posix_acl_access')):
            attributes = {}
            def set_attribute(_fd, name, value):
                if name == rejected: raise OSError('unsupported attribute: ' + name)
                attributes[name] = value
            out = self.root / f'output-{index}'
            with patch.object(q, 'check_source', return_value=2), \
                    patch.object(q, 'text_command', side_effect=command), \
                    patch.object(q.os, 'setxattr', create=True, side_effect=set_attribute), \
                    patch.object(q.os, 'getxattr', create=True, side_effect=lambda _fd, name: attributes[name]), \
                    patch.object(q, 'execute_process') as execute:
                self.assertEqual(q.qualification(self.root, source, out, self.root / 'target', 10), 1)
            execute.assert_not_called()
            record = json.loads((out / 'run.json').read_text())
            self.assertIn(rejected, record['error'])
            self.assertEqual(record['source_files_final'], 2)
            temporary = Path(record['environment']['TMPDIR'])
            self.assertEqual(temporary.parent, self.root / 'target/qualification')
            self.assertEqual(list(temporary.iterdir()), [])

    def test_docker_e02_scope_requires_retained_same_pair_evidence_and_derived_counts(self):
        reports, artifacts, identity, _, _ = self.report_fixture()
        artifacts['rava']['magic'] = '7f454c46'
        evidence = self.root / 'e02.json'
        rows = reports['e02']['processes']
        self.write_process_logs(self.root / 'target/qualification/e02-processes-owned', rows,
                                [f'{index:04d}' for index in range(len(rows))])
        logs = q.retain_e02_process_logs(self.root, self.root, reports['e02'])
        evidence.write_text(json.dumps(reports['e02']))
        report = {'status': 'passed', 'milestone': 'E02', 'source_commit': 'a' * 40,
                  'target': 'aarch64-unknown-linux-gnu', 'gate_counts': {'rust': 2},
                  'workflow_counts': {'passed': 2}, 'artifacts': artifacts,
                  'source_files_before': 23, 'source_files_after': 23,
                  'stage_counts': {'stdlib': {'operations': docker.string_operations(),
                                              'engines': ['reference', 'native']},
                                   'e02': q.e02_counts(reports['e02'])},
                  'stdlib_identity': identity, 'e02_process_logs': logs,
                  'records': {'e02.json': q.sha(evidence),
                              **{row['path'] + '/' + name: value['sha256']
                                 for row in logs['processes'] for name, value in row['files'].items()}}}
        def validate(value):
            return validate_driver_report('tools/qualify_stdlib.py', value, 'a' * 40, self.root)
        self.assertEqual(validate(report)['milestone'], 'E02')
        for key, value in [('source_commit', 'b' * 40), ('target', 'aarch64-apple-darwin'),
                           ('milestone', 'E01'), ('source_files_after', 22)]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                validate({**report, key: value})
        changed = copy.deepcopy(report)
        changed['stage_counts']['e02']['commands'] += 1
        with self.assertRaisesRegex(ValueError, 'counts'): validate(changed)
        with self.assertRaisesRegex(ValueError, 'retained report bytes'):
            validate_driver_report('tools/qualify_stdlib.py', report, 'a' * 40)
        evidence.write_text('{}')
        with self.assertRaisesRegex(ValueError, 'identity'): validate(report)

    def release_fixture(self):
        directory = self.root / 'release'
        directory.mkdir()
        manifest = {'commit': 'a' * 40, 'timestamp': 100, 'files': {'source': 'b' * 64}}
        identity = {'commit': manifest['commit'], 'clean': True, 'files': manifest['files'],
                    'manifest_sha256': hashlib.sha256(json.dumps(manifest['files'], sort_keys=True).encode()).hexdigest()}
        source = {key: value for key, value in identity.items() if key != 'files'}
        gate = {'stage_counts': {'stdlib': {'operations': 16, 'operation_cases': 59}},
                'stdlib_identity': {'bundle_digest': 'c' * 64, 'bridge_digest': 'd' * 64}}
        binaries = {'rava': b'compiler', 'rava-lsp': b'language server', 'librava_runtime.a': b'runtime'}
        release = {'source': source, 'source_timestamp': 100, 'target': 'aarch64-unknown-linux-gnu',
                   'standard_library': gate['stdlib_identity'],
                   'artifacts': {name: {'sha256': hashlib.sha256(data).hexdigest(), 'bytes': len(data)}
                                 for name, data in binaries.items()}}
        standard = {'operations': 16, 'operation_cases': 59, 'engines': ['reference', 'native'],
                    'bridge_digest': 'd' * 64, 'package_lock_schema': 2,
                    'mismatched_runtime_rejected': True, 'installed_sources_readonly': True,
                    'editor_features': {'completion_operations': 16, 'public_hover': True,
                                        'public_signature': True, 'private_intrinsics_hidden': True},
                    'definition_navigation': True, 'source_removed_before_execution': True}
        ecosystem = self.e02_fixture(release['artifacts'], gate['stdlib_identity'])
        gate['stage_counts']['e02'] = q.e02_counts(ecosystem)
        commands = [{'label': 'legacy-positive', 'status': 'passed', 'exit_code': 0, 'expected_success': True},
                    {'label': 'legacy-negative', 'status': 'failed', 'exit_code': 2, 'expected_success': False,
                     'error': 'process exited 2'}]
        for index, command in enumerate(ecosystem['commands']):
            code = command['expected_exit']
            commands.append({'label': f'e02-{index:04d}', 'status': 'failed' if code else 'passed',
                             'exit_code': code, 'expected_exit': code, 'expected_success': code == 0,
                             'stdout_sha256': command['stdout_sha256'],
                             **({'error': 'process exited 1'} if code else {})})
        for index, command in enumerate(ecosystem['source_removed_native']['results']):
            commands.append({'label': f'e02-native-without-sources-{index}', 'status': 'passed',
                             'exit_code': 0, 'expected_success': True, 'stdout_sha256': command['stdout_sha256'],
                             'command': ['/native', *[os.fsdecode(bytes.fromhex(arg)) for arg in command['arguments_hex']]]})
        commands.append({'label': 'e02-lsp', 'status': 'passed', 'exit_code': 0,
                         'expected_success': True, 'stdout_sha256': e02.digest(b'frames')})
        selected = [row for row in commands if row['label'].startswith('e02-')]
        installation = directory / 'installation'
        installation.mkdir()
        self.write_process_logs(installation, selected, [row['label'] for row in selected])
        logs = q.release_e02_process_logs(installation, commands)
        editor = {'status': 'passed', 'failure_definition': True, 'private_intrinsics_hidden': True,
                  'modules': [{'module': module, 'completion_operations': len(e02.OPERATIONS[module]),
                               'hover': 'public operation', 'signature': {'label': 'public signature', 'parameters': []},
                               'definition_navigation': True} for module in ['Rava.Arguments', 'Rava.Codec', 'Rava.Json']]}
        report = {'status': 'passed', 'source': source, 'target': release['target'], 'release': release,
                  'deterministic_packaging': True, 'installation': {'status': 'passed', 'checks': len(commands),
                      'commands': commands, 'e02': ecosystem, 'e02_editor': editor, 'e02_process_logs': logs,
                      'source_removed_before_native_execution': True, 'standard_library': standard}}
        archive = directory / 'rava-test.tar.gz'
        with tarfile.open(archive, 'w:gz') as bundle:
            for name, data in {**{'bin/' + name: data for name, data in binaries.items()},
                               'release.json': json.dumps(release).encode(),
                               **{'share/rava/qualification/e02/' + name: (e02.ROOT / 'examples/complete/e02' / name).read_bytes()
                                  for name in e02.SOURCE_PATHS}}.items():
                member = tarfile.TarInfo('rava-test/' + name)
                member.size = len(data)
                bundle.addfile(member, io.BytesIO(data))
        report['archive'] = {'path': archive.name, 'sha256': q.sha(archive), 'bytes': archive.stat().st_size}
        archive.with_suffix('.gz.sha256').write_text(report['archive']['sha256'] + '  ' + archive.name + '\n')
        (directory / 'source.json').write_text(json.dumps(identity))
        (directory / 'report.json').write_text(json.dumps(report))
        return directory, manifest, gate, report

    def test_docker_release_is_explicit_sequential_and_ecosystem_only(self):
        ordinary = docker.container_script('tools/qualify_stdlib.py', 123)
        self.assertNotIn('run_container_release', ordinary)
        enabled = docker.container_script('tools/qualify_stdlib.py', 123, True, 456)
        self.assertTrue(enabled.startswith('set -eu\n'))
        self.assertLess(enabled.index('--report-dir /out/gate'), enabled.index('from docker_service_qualification'))
        self.assertIn("Path('/out/release'), 456)", enabled)
        with self.assertRaises(ValueError):
            docker.container_script('tools/qualify_m07.py', 123, True)

    def test_exported_release_binds_source_archive_artifacts_and_installation(self):
        directory, manifest, gate, report = self.release_fixture()
        self.assertEqual(docker.validate_release_report(directory, manifest, gate)['status'], 'passed')
        for mutation in ('source', 'scope', 'identity', 'artifact', 'archive'):
            altered = copy.deepcopy(report)
            if mutation == 'source': altered['source']['commit'] = 'e' * 40
            elif mutation == 'scope': altered['installation']['standard_library']['source_removed_before_execution'] = False
            elif mutation == 'identity': altered['release']['standard_library']['bundle_digest'] = 'e' * 64
            elif mutation == 'artifact': altered['release']['artifacts']['rava']['sha256'] = 'e' * 64
            else: altered['archive']['sha256'] = 'e' * 64
            (directory / 'report.json').write_text(json.dumps(altered))
            with self.subTest(mutation=mutation), self.assertRaises(ValueError):
                docker.validate_release_report(directory, manifest, gate)
        (directory / 'report.json').write_text(json.dumps(report))
        (directory / report['archive']['path']).write_bytes(b'changed archive')
        with self.assertRaises(ValueError): docker.validate_release_report(directory, manifest, gate)

    def test_release_expected_exits_and_e02_command_bindings_are_exact(self):
        directory, manifest, gate, report = self.release_fixture()
        rows = report['installation']['commands']
        failed = next(i for i, row in enumerate(rows) if row.get('expected_exit') == 1)
        positive = next(i for i, row in enumerate(rows) if row.get('expected_exit') == 0)
        removed = next(i for i, row in enumerate(rows) if row['label'] == 'e02-native-without-sources-2')
        for index, update in [(failed, {'expected_exit': True}), (failed, {'expected_exit': 0}),
                              (failed, {'exit_code': 2, 'error': 'process exited 2'}),
                              (failed, {'exit_code': -15}), (failed, {'error': 'process timeout'}),
                              (positive, {'expected_exit': None}),
                              (positive, {'stdout_sha256': 'f' * 64}),
                              (removed, {'command': ['/native', '--', '?']}),
                              (removed, {'status': 'failed', 'exit_code': 1, 'expected_success': False,
                                         'error': 'process exited 1'})]:
            changed = copy.deepcopy(report)
            changed['installation']['commands'][index].update(update)
            (directory / 'report.json').write_text(json.dumps(changed))
            with self.subTest(index=index, update=update), self.assertRaises(ValueError):
                docker.validate_release_report(directory, manifest, gate)

    def test_release_e02_requires_shipping_pair_full_results_and_editor_features(self):
        directory, manifest, gate, report = self.release_fixture()
        changes = [lambda i: i.pop('e02'),
                   lambda i: i['e02']['pair']['compiler'].update(sha256='1' * 64),
                   lambda i: i['e02']['operations'].pop(),
                   lambda i: i['e02']['source_removed_native'].update(cases=44),
                   lambda i: i['e02']['source_removed_native']['results'][0].update(stdout_sha256='f' * 64),
                   lambda i: i['e02']['tests'][0].update(target='aarch64-apple-darwin'),
                   lambda i: i.pop('e02_editor'),
                   lambda i: i['e02_editor'].update(failure_definition=False),
                   lambda i: i['e02_editor'].update(private_intrinsics_hidden=False),
                   lambda i: i['e02_editor']['modules'].pop()]
        for index in range(3):
            changes += [lambda i, n=index: i['e02_editor']['modules'][n].update(completion_operations=0),
                        lambda i, n=index: i['e02_editor']['modules'][n].update(hover=''),
                        lambda i, n=index: i['e02_editor']['modules'][n].update(signature={}),
                        lambda i, n=index: i['e02_editor']['modules'][n].update(definition_navigation=False),
                        lambda i, n=index: i['e02_editor']['modules'][n].update(hover='_rava_private')]
        for index, change in enumerate(changes):
            changed = copy.deepcopy(report)
            change(changed['installation'])
            (directory / 'report.json').write_text(json.dumps(changed))
            with self.subTest(index=index), self.assertRaises((ValueError, KeyError)):
                docker.validate_release_report(directory, manifest, gate)

    def test_release_archive_must_ship_the_qualified_e02_fixture_bytes(self):
        directory, manifest, gate, report = self.release_fixture()
        path = directory / report['archive']['path']
        with tarfile.open(path, 'r:gz') as archive:
            members = [(member.name, archive.extractfile(member).read()) for member in archive]
        with tarfile.open(path, 'w:gz') as archive:
            for name, data in members:
                if name.endswith('/qualification/e02/app.rava'):
                    data += b'\n# changed after qualification\n'
                member = tarfile.TarInfo(name)
                member.size = len(data)
                archive.addfile(member, io.BytesIO(data))
        report['archive'].update(sha256=q.sha(path), bytes=path.stat().st_size)
        path.with_suffix('.gz.sha256').write_text(report['archive']['sha256'] + '  ' + path.name + '\n')
        (directory / 'report.json').write_text(json.dumps(report))
        with self.assertRaisesRegex(ValueError, 'qualification source differs'):
            docker.validate_release_report(directory, manifest, gate)

    def test_raw_process_logs_are_retained_once_with_exact_hashes_and_records(self):
        directory = self.root / 'target/qualification/e02-processes-owned'
        row = {'expected_exit': 0, 'status': 'passed', 'exit_code': 0, 'stdout_sha256': e02.digest(b'50\n')}
        self.write_process_logs(directory, [row], ['0000'])
        report = {'status': 'passed', 'processes': [row]}
        out = self.root / 'out'
        out.mkdir()
        retained = q.retain_e02_process_logs(self.root, out, report)
        self.assertEqual(retained['files'], 3)
        self.assertEqual(retained, q.retain_e02_process_logs(self.root, out, report))
        for name in q.PROCESS_FILES:
            self.assertEqual((out / 'e02-processes/0000' / name).read_bytes(), (directory / '0000' / name).read_bytes())
        for filename, contents in [('stdout.log', b'51\n'), ('stderr.log', b'noise'), ('process.json', b'{}')]:
            path = out / 'e02-processes/0000' / filename
            original = path.read_bytes()
            path.write_bytes(contents)
            with self.subTest(file=filename), self.assertRaises(ValueError):
                q.retain_e02_process_logs(self.root, out, report)
            path.write_bytes(original)
        (out / 'e02-processes/extra').mkdir()
        with self.assertRaisesRegex(ValueError, 'unexpected entries'):
            q.retain_e02_process_logs(self.root, out, report)

    def test_failed_process_logs_retain_diagnostic_bytes_and_reject_escape_or_symlink(self):
        directory = self.root / 'target/qualification/e02-processes-owned'
        row = {'expected_exit': 0, 'status': 'failed', 'exit_code': 1, 'stdout_sha256': e02.digest(b''),
               'error': 'process exited 1'}
        self.write_process_logs(directory, [row], ['0000'])
        (directory / '0000/stderr.log').write_bytes(b'retained failure diagnostic')
        report = {'status': 'failed', 'processes': [row]}
        out = self.root / 'out'
        out.mkdir()
        retained = q.retain_e02_process_logs(self.root, out, report)
        self.assertEqual(retained['processes'][0]['files']['stderr.log']['bytes'], 27)
        row['log'] = str(self.root / 'outside/0000')
        Path(row['log']).mkdir(parents=True)
        with self.assertRaisesRegex(ValueError, 'outside the owned'):
            q.retain_e02_process_logs(self.root, out, report)
        row['log'] = str(directory / '0000')
        stdout = directory / '0000/stdout.log'
        stdout.unlink()
        stdout.symlink_to(directory / '0000/stderr.log')
        with self.assertRaisesRegex(ValueError, 'regular file'):
            q.retain_e02_process_logs(self.root, out, report)

    def test_release_raw_logs_reject_changed_bytes_missing_files_and_unlisted_directories(self):
        directory, manifest, gate, report = self.release_fixture()
        for name, data in [('stdout.log', b'changed'), ('stderr.log', b'noise'), ('process.json', b'{}')]:
            path = directory / 'installation/e02-0000' / name
            original = path.read_bytes()
            path.write_bytes(data)
            with self.subTest(name=name), self.assertRaises(ValueError):
                docker.validate_release_report(directory, manifest, gate)
            path.write_bytes(original)
        path = directory / 'installation/e02-0000/stdout.log'
        original = path.read_bytes()
        path.unlink()
        with self.assertRaisesRegex(ValueError, 'inventory'):
            docker.validate_release_report(directory, manifest, gate)
        path.write_bytes(original)
        changed = copy.deepcopy(report)
        editor = next(row for row in changed['installation']['commands'] if row['label'] == 'e02-lsp')
        editor.update(status='failed', expected_success=False, exit_code=1, error='process exited 1')
        (directory / 'report.json').write_text(json.dumps(changed))
        with self.assertRaisesRegex(ValueError, 'editor process'):
            docker.validate_release_report(directory, manifest, gate)
        (directory / 'report.json').write_text(json.dumps(report))
        (directory / 'installation/e02-unlisted').mkdir()
        with self.assertRaisesRegex(ValueError, 'directories'):
            docker.validate_release_report(directory, manifest, gate)

    def test_release_rejects_flat_process_logs_when_installation_logs_are_missing(self):
        directory, manifest, gate, _ = self.release_fixture()
        installation = directory / 'installation'
        for path in installation.iterdir():
            path.rename(directory / path.name)
        with self.assertRaisesRegex(ValueError, 'process directories'):
            docker.validate_release_report(directory, manifest, gate)

    def test_release_failure_keeps_passed_gate_and_final_source_checks(self):
        root = self.root.resolve() / 'workspace'
        root.mkdir()
        output = self.root.resolve() / 'out'
        output.mkdir()
        (root / 'crates/rava-codegen/src').mkdir(parents=True)
        (root / 'crates/rava-codegen/src/lib.rs').write_text('pub const NATIVE_OPTIMIZATION: &str = "-O0";')
        (root / 'rust-toolchain.toml').write_text('[toolchain]\nchannel = "1.96.0"\n')
        manifest = root / 'source.json'
        manifest.write_text(json.dumps({'commit': 'a' * 40, 'files': {'source': 'b' * 64}}))
        gate = output / 'gate'
        gate.mkdir()
        (gate / 'run.json').write_text('{"status":"passed"}')
        before = (gate / 'run.json').read_bytes()
        def failed(command, log, workspace, environment, timeout, scope):
            self.assertEqual(environment['CARGO_BUILD_JOBS'], '1')
            self.assertEqual(environment['RUSTUP_TOOLCHAIN'], '1.96.0')
            self.assertEqual(command[-1], '--native-optimization=-O0')
            temporary = Path(environment['TMPDIR'])
            self.assertEqual(temporary.parent, self.volume)
            self.assertTrue(temporary.is_dir())
            (temporary / 'owned').write_bytes(b'cleanup after settlement')
            log.write_text('release failed\n')
            return 1, False
        with patch.object(docker, 'validate_driver_report'), patch.object(q, 'check_source', return_value=1), \
                patch.object(docker, 'retire_container_debug', return_value={'status': 'removed'}), \
                patch('m06_campaign.execute_process', side_effect=failed):
            self.assertEqual(docker.run_container_release(root, manifest, gate, output / 'release', 10), 1)
        record = json.loads((output / 'release-qualification.json').read_text())
        self.assertEqual(record['status'], 'failed')
        self.assertIn('extracted release failed', record['error'])
        self.assertEqual(record['source_files_before'], record['source_files_after'])
        self.assertEqual((gate / 'run.json').read_bytes(), before)
        self.assertEqual(record['temporary_directory']['cleanup_scope'], 'qualification_volume')
        self.assertEqual(record['temporary_directory']['volume'], self.volume_name)
        self.assertTrue(Path(record['temporary_directory']['path']).is_dir())

    def test_release_child_uses_owned_volume_temp_for_the_container_lifetime(self):
        root, output = self.root.resolve() / 'workspace', self.root.resolve() / 'out'
        (root / 'crates/rava-codegen/src').mkdir(parents=True)
        (root / 'crates/rava-codegen/src/lib.rs').write_text('pub const NATIVE_OPTIMIZATION: &str = "-O0";')
        (root / 'rust-toolchain.toml').write_text('[toolchain]\nchannel = "1.96.0"\n')
        (root / 'tools').mkdir()
        (root / 'tools/release.py').write_text(
            'import json, os, tempfile\nfrom pathlib import Path\n'
            'temporary = Path(tempfile.gettempdir())\n'
            'assert temporary == Path(os.environ["TMPDIR"])\n'
            '(temporary / "child-output").write_bytes(b"owned temporary bytes")\n'
            'print(json.dumps({"temporary": str(temporary), "existed_before_exit": temporary.is_dir()}))\n')
        manifest = root / 'source.json'
        manifest.write_text(json.dumps({'commit': 'a' * 40, 'files': {'source': 'b' * 64}}))
        gate = output / 'gate'
        gate.mkdir(parents=True)
        (gate / 'run.json').write_text('{"status":"passed"}')
        with patch.object(docker, 'validate_driver_report'), patch.object(q, 'check_source', return_value=1), \
                patch.object(docker, 'retire_container_debug', return_value={'status': 'removed'}), \
                patch.object(docker, 'validate_release_report', return_value={'status': 'passed'}):
            self.assertEqual(docker.run_container_release(root, manifest, gate, output / 'release', 10), 0)
        record = json.loads((output / 'release-qualification.json').read_text())
        child = json.loads((output / 'release.log').read_text())
        selected = Path(record['environment']['TMPDIR'])
        self.assertEqual(selected.parent, self.volume)
        self.assertTrue(selected.name.startswith('rt-'))
        self.assertFalse(selected.is_relative_to(root))
        self.assertEqual(child, {'temporary': str(selected), 'existed_before_exit': True})
        self.assertEqual(record['temporary_directory'], {'path': str(selected), 'cleanup_scope': 'qualification_volume',
                                                         'volume': self.volume_name, 'lifetime': 'container'})
        self.assertTrue(selected.is_dir())
        self.assertTrue((gate / 'run.json').is_file())

    def test_interrupted_nested_session_keeps_scratch_until_container_teardown(self):
        import m06_campaign
        root, output = self.root.resolve() / 'workspace', self.root.resolve() / 'out'
        (root / 'crates/rava-codegen/src').mkdir(parents=True)
        (root / 'crates/rava-codegen/src/lib.rs').write_text('pub const NATIVE_OPTIMIZATION: &str = "-O0";')
        (root / 'rust-toolchain.toml').write_text('[toolchain]\nchannel = "1.96.0"\n')
        (root / 'tools').mkdir()
        ready, observed = self.root / 'nested-ready', self.root / 'nested-observed'
        child = (
            'import os, tempfile, time\nfrom pathlib import Path\n'
            'temporary = Path(tempfile.gettempdir())\n'
            f'ready = Path({str(ready)!r})\n'
            'pending = ready.with_suffix(".pending")\n'
            'pending.write_text(str(os.getpid()))\n'
            'pending.replace(ready)\n'
            'deadline = time.monotonic() + 10\n'
            'while not (temporary / "continue").exists() and time.monotonic() < deadline: time.sleep(0.01)\n'
            f'observed = Path({str(observed)!r})\n'
            'pending = observed.with_suffix(".pending")\n'
            'pending.write_text(str(temporary.is_dir()))\n'
            'pending.replace(observed)\n'
            'time.sleep(30)\n')
        (root / 'tools/release.py').write_text(
            'import subprocess, sys, time\n'
            f'subprocess.Popen([sys.executable, "-c", {child!r}], start_new_session=True, '
            'stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)\n'
            'time.sleep(30)\n')
        manifest = root / 'source.json'
        manifest.write_text(json.dumps({'commit': 'a' * 40, 'files': {'source': 'b' * 64}}))
        gate = output / 'gate'
        gate.mkdir(parents=True)
        (gate / 'run.json').write_text('{"status":"passed"}')
        real_clock = time.monotonic
        def after_readiness(): return real_clock() + (1000 if ready.exists() else 0)
        try:
            with patch.object(docker, 'validate_driver_report'), patch.object(q, 'check_source', return_value=1), \
                    patch.object(docker, 'retire_container_debug', return_value={'status': 'removed'}), \
                    patch.object(m06_campaign.time, 'monotonic', side_effect=after_readiness):
                self.assertEqual(docker.run_container_release(root, manifest, gate, output / 'release', 5), 1)
            record = json.loads((output / 'release-qualification.json').read_text())
            self.assertTrue(record['interrupted'])
            selected = Path(record['temporary_directory']['path'])
            self.assertEqual(selected.parent, self.volume)
            self.assertEqual(record['temporary_directory']['cleanup_scope'], 'qualification_volume')
            self.assertTrue(selected.is_dir())
            os.kill(int(ready.read_text()), 0)
            (selected / 'continue').touch()
            deadline = real_clock() + 3
            while not observed.exists() and real_clock() < deadline: time.sleep(0.01)
            self.assertEqual(observed.read_text(), 'True')
        finally:
            # The test owns this detached fixture; real runs settle every nested
            # session by stopping the container before removing its volume.
            if ready.exists():
                try: os.killpg(int(ready.read_text()), signal.SIGKILL)
                except ProcessLookupError: pass

    def test_exported_release_requires_each_public_editor_feature(self):
        directory, manifest, gate, report = self.release_fixture()
        for key in ('completion_operations', 'public_hover', 'public_signature', 'private_intrinsics_hidden'):
            for value in (None, 15 if key == 'completion_operations' else False):
                changed = copy.deepcopy(report)
                changed['installation']['standard_library']['editor_features'][key] = value
                (directory / 'report.json').write_text(json.dumps(changed))
                with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                    docker.validate_release_report(directory, manifest, gate)

    def debug_retirement_fixture(self):
        root = self.root.resolve() / 'workspace'
        debug = root / 'target/debug'
        debug.mkdir(parents=True)
        (debug / 'build.o').write_bytes(b'owned build bytes')
        (root / 'source.rava').write_bytes(b'preserved source')
        report = root / 'target/qualification/report.json'
        report.parent.mkdir()
        report.write_bytes(b'preserved qualification report')
        gate_directory = self.root.resolve() / 'out/gate'
        (gate_directory / 'pair').mkdir(parents=True)
        records, artifacts = {}, {}
        names = {'verify.log', 'source.json', 'payload-identity.json', *q.REPORTS.values()}
        for name in (*q.ARTIFACTS, 'zed_rava.wasm'):
            relative = 'pair/' + name
            path = gate_directory / relative
            path.write_bytes(('retained ' + name).encode())
            artifacts[name] = {'path': relative, 'bytes': path.stat().st_size, 'sha256': q.sha(path)}
            names.add(relative)
        for name in names:
            path = gate_directory / name
            if not path.exists(): path.write_bytes(b'retained evidence')
            records[name] = q.sha(path)
        gate = {'status': 'passed', 'source_commit': 'a' * 40, 'artifacts': artifacts, 'records': records}
        (gate_directory / 'run.json').write_text(json.dumps(gate))
        output = gate_directory.parent / 'debug-cleanup.json'
        return root, gate_directory, gate, output

    def test_debug_retirement_removes_only_owned_build_after_retained_evidence_matches(self):
        root, directory, gate, output = self.debug_retirement_fixture()
        outside = self.root.resolve() / 'outside'
        outside.mkdir()
        (outside / 'sentinel').write_bytes(b'outside bytes')
        (root / 'target/debug/alias').symlink_to(outside, target_is_directory=True)
        os.link(root / 'target/debug/build.o', root / 'target/debug/second.o')
        with patch.object(docker, 'CONTAINER_WORKSPACE', root):
            record = docker.retire_container_debug(root, directory, gate, output)
        self.assertEqual(record['status'], 'removed')
        self.assertEqual(record['path'], str(root / 'target/debug'))
        self.assertGreater(record['allocated_bytes'], 0)
        self.assertGreater(record['logical_bytes'], 0)
        self.assertEqual(record['evidence_files_verified'], len(gate['records']))
        self.assertEqual(record['evidence_files_verified_after'], len(gate['records']))
        self.assertFalse((root / 'target/debug').exists())
        self.assertEqual((root / 'source.rava').read_bytes(), b'preserved source')
        self.assertEqual((root / 'target/qualification/report.json').read_bytes(), b'preserved qualification report')
        self.assertEqual((outside / 'sentinel').read_bytes(), b'outside bytes')
        for name, digest in gate['records'].items(): self.assertEqual(q.sha(directory / name), digest)

    def test_debug_retirement_rejects_host_scope_symlink_target_and_changed_evidence(self):
        root, directory, gate, output = self.debug_retirement_fixture()
        with self.assertRaises(ValueError): docker.retire_container_debug(root, directory, gate, output)
        with patch.object(docker, 'CONTAINER_WORKSPACE', root):
            path = directory / 'verify.log'
            before = path.read_bytes()
            path.write_bytes(b'changed retained log')
            with self.assertRaises(ValueError): docker.retire_container_debug(root, directory, gate, output)
            self.assertTrue((root / 'target/debug/build.o').is_file())
            path.write_bytes(before)
            target = root / 'target'
            original = root / 'saved-target'
            target.rename(original)
            target.symlink_to(original, target_is_directory=True)
            with self.assertRaises(OSError): docker.retire_container_debug(root, directory, gate, output)
            self.assertTrue((original / 'debug/build.o').is_file())


if __name__ == '__main__':
    unittest.main()
