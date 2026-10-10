"""C11 harness contracts; synthetic receipts/processes need no compiler build."""
import contextlib
import copy
import io
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import concept_performance as campaign
from benchmark import ProcessFailure, sha


def explain(helpers=1):
    return dict(verified=True, schema_version=1, records=[], variants=[], functions=[
        dict(name=name, blocks=[dict(instructions=[{}])])
        for name in ['main'] + [f'$comparison{i}' for i in range(helpers)]])


def rows():
    return dict(repeated=[dict(size=size, metrics=dict(helpers=2), ir_bytes=100 * size)
                          for size in campaign.REPEATS],
                nominals=[dict(size=size, metrics=dict(helpers=2 * size))
                          for size in campaign.NOMINALS],
                sort=[dict(size=size, instructions=100 * 3**i)
                      for i, size in enumerate(campaign.SIZES)],
                unique=[dict(size=size, instructions=100 * 5**i)
                        for i, size in enumerate(campaign.SIZES)])


def scaling():
    def row(size, elapsed, ir_bytes):
        samples = [dict(build=dict(status='passed', elapsed_ns=elapsed),
                        run=dict(status='passed'),
                        clang=[dict(exit_code=0, ir=dict(bytes=ir_bytes)), dict(exit_code=0)])
                   for _ in range(3)]
        return dict(bindings=size, samples=samples, median_build_ns=elapsed, ir_bytes=ir_bytes)
    return dict(status='passed', source=dict(commit='candidate'), samples=3,
                artifacts={'rava': 'compiler', 'librava_runtime.a': 'runtime'},
                rows=[row(5000, 10, 100), row(20000, 60, 26_000_000)], fourfold_build_ratio=6)


class Generators(unittest.TestCase):
    def test_repeated_and_distinct_types_use_every_row(self):
        for size in campaign.REPEATS:
            source, expected = campaign.repeated(size)
            self.assertEqual(source.count(' be left is right'), size)
            self.assertIn(f'return check{size-1}\n', source)
            self.assertEqual(expected, 'true\n')
        for size in campaign.NOMINALS:
            source, _ = campaign.nominal(size)
            self.assertEqual(source.count('closed type'), size)
            for index in range(size):
                self.assertIn(f'let check{index} be left{index} is right{index}', source)

    def test_collection_cardinality_stability_and_worst_case(self):
        for size in campaign.SIZES:
            for kind in ('sort', 'unique'):
                source, output = campaign.collection(kind, size)
                values = [(int(rank), int(serial)) for rank, serial in
                          re.findall(r'Token \{rank: (\d+), serial: (\d+)\}', source)]
                self.assertEqual(len(values), size)
                actual = json.loads(output)
                self.assertEqual(sorted(actual), list(range(size)))
                if kind == 'sort':
                    # Independent rank grouping retains input order inside each group.
                    expected = [serial for rank in range(7) for key, serial in values if key == rank]
                    self.assertEqual(actual, expected)
                else:
                    self.assertEqual(len(set(rank for rank, _ in values)), size)
                    self.assertEqual(actual, list(range(size)))
        with self.assertRaises(ValueError):
            campaign.collection('sort', 1000)


class Measurements(unittest.TestCase):
    def test_verified_helper_inventory_requires_all_shapes(self):
        self.assertEqual(campaign.metrics(explain(2)), dict(functions=3, helpers=2, blocks=3,
                                                          instructions=3, records=0, variants=0))
        mutations = [dict(verified=False), dict(schema_version=2), dict(functions=[]),
                     dict(functions=explain()['functions'] * 1024)]
        for change in mutations:
            with self.assertRaises(ValueError):
                campaign.metrics({**explain(), **change})
        malformed = explain()
        del malformed['functions'][0]['blocks'][0]['instructions']
        with self.assertRaises(ValueError):
            campaign.metrics(malformed)

    def test_growth_accepts_boundary_and_rejects_excess(self):
        value = rows()
        value['repeated'][-1]['ir_bytes'] = value['repeated'][-2]['ir_bytes'] * 6
        self.assertEqual(campaign.structural_checks(value)['repeated_ir'], [6])
        for section, field in [('repeated', 'ir_bytes'), ('sort', 'instructions'), ('unique', 'instructions')]:
            changed = copy.deepcopy(value)
            changed[section][-1][field] += 1
            with self.assertRaises(ValueError):
                campaign.structural_checks(changed)
        for section in ('repeated', 'nominals'):
            changed = copy.deepcopy(value)
            changed[section][-1]['metrics']['helpers'] += 1
            with self.assertRaises(ValueError):
                campaign.structural_checks(changed)

    def test_every_size_row_is_required(self):
        for section in rows():
            for change in ('missing', 'duplicate', 'reordered'):
                altered = rows()
                if change == 'missing':
                    altered[section].pop()
                elif change == 'duplicate':
                    altered[section][-1] = altered[section][0]
                else:
                    altered[section].reverse()
                with self.subTest(section=section, change=change), self.assertRaises(ValueError):
                    campaign.structural_checks(altered)

    def test_nonfinite_and_boolean_metrics_reject(self):
        for value in [0, -1, True, float('nan'), float('inf'), '3']:
            with self.subTest(value=value), self.assertRaises(ValueError):
                campaign.positive(value, 'metric')

    def test_ordinary_thresholds_use_larger_absolute_or_relative_allowance(self):
        for before in [dict(elapsed_ns=100, peak_rss_bytes=100),
                       dict(elapsed_ns=100_000_000, peak_rss_bytes=100_000_000)]:
            after = {key: value + max(value * .1, campaign.BOUNDS[
                'ordinary_time_ns' if key == 'elapsed_ns' else 'ordinary_rss_bytes'])
                     for key, value in before.items()}
            campaign.ordinary_comparison([before] * 9, [after] * 9)
            for key in before:
                with self.assertRaises(ValueError):
                    campaign.ordinary_comparison([before] * 9, [{**after, key: after[key]+1}] * 9)
        with self.assertRaises(ValueError):
            campaign.ordinary_comparison([before] * 8, [before] * 9)


class Identity(unittest.TestCase):
    def test_baseline_binds_approved_source_and_each_artifact(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            artifacts = {}
            for name in ('rava', 'librava_runtime.a'):
                path = root / name
                path.write_bytes(name.encode())
                artifacts[name] = dict(sha256=sha(path), bytes=path.stat().st_size)
            record = dict(status='approved', source_commit=campaign.BASELINE, target='fixture',
                          gate=dict(artifacts=artifacts))
            review = root / 'review.json'
            review.write_text(json.dumps(record))
            self.assertEqual(campaign.baseline_identity(root, review)['commit'], campaign.BASELINE)
            mutations = []
            for key, value in [('status', 'failed'), ('source_commit', 'different')]:
                mutations.append({**record, key: value})
            for name in artifacts:
                for field in ('sha256', 'bytes'):
                    mutation = copy.deepcopy(record)
                    mutation['gate']['artifacts'][name][field] = 'wrong' if field == 'sha256' else 0
                    mutations.append(mutation)
            for mutation in mutations:
                review.write_text(json.dumps(mutation))
                with self.assertRaises(ValueError):
                    campaign.baseline_identity(root, review)

    def test_scaling_receipt_keeps_original_bounds_and_all_samples(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'scaling.json'
            def check(value):
                path.write_text(json.dumps(value))
                return campaign.scaling_identity(path, dict(commit='candidate'), 'compiler', 'runtime')
            self.assertEqual(check(scaling())['fourfold_build_ratio'], 6)
            mutations = []
            for key, value in [('status', 'failed'), ('source', dict(commit='other')),
                               ('artifacts', dict(rava='other', **{'librava_runtime.a': 'runtime'})),
                               ('samples', 2), ('fourfold_build_ratio', 5)]:
                mutations.append({**scaling(), key: value})
            for change in ('size', 'missing', 'samples', 'median', 'stage', 'ir', 'status', 'ceiling'):
                value = scaling()
                row = value['rows'][-1]
                if change == 'size': row['bindings'] = 5000
                elif change == 'missing': value['rows'].pop()
                elif change == 'samples': row['samples'].pop()
                elif change == 'median': row['median_build_ns'] = 50
                elif change == 'stage': row['samples'][0]['clang'].pop()
                elif change == 'ir': row['samples'][0]['clang'][0]['ir']['bytes'] = 1
                elif change == 'status': row['samples'][0]['build']['status'] = 'failed'
                else:
                    row['ir_bytes'] += 1
                    for sample in row['samples']: sample['clang'][0]['ir']['bytes'] += 1
                mutations.append(value)
            for index, value in enumerate(mutations):
                with self.subTest(index=index), self.assertRaises(ValueError):
                    check(value)


class ProcessContracts(unittest.TestCase):
    def test_clang_wrapper_preserves_arguments_output_and_exit(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            wrapper, clang, capture = [root / name for name in ('wrapper.py', 'fake-clang', 'argv.json')]
            wrapper.write_text(campaign.WRAPPER)
            clang.write_text('#!' + sys.executable + '\nimport json,os,signal,sys\n'
                             'open(os.environ["CAPTURE"],"w").write(json.dumps(sys.argv[1:]))\n'
                             'print("compiler output"); print("compiler error",file=sys.stderr)\n'
                             'code=int(os.environ["EXIT"])\n'
                             'if code < 0: os.kill(os.getpid(),-code)\n'
                             'sys.exit(code)\n')
            clang.chmod(0o755)
            module = root / 'a space' / 'module.ll'
            module.parent.mkdir()
            module.write_bytes(b'; fixture\n')
            args = [str(module), '-o', str(root / 'result object.o'), '-DNAME=$literal', 'a"b']
            before = dict(os.environ)
            for index, code in enumerate((0, 7, -signal.SIGTERM, -signal.SIGKILL)):
                log = root / f'clang-{index}.jsonl'
                env = dict(os.environ, RAVA_CONCEPT_CLANG=str(clang), RAVA_CONCEPT_LOG=str(log),
                           CAPTURE=str(capture), EXIT=str(code))
                result = subprocess.run([sys.executable, wrapper, *args], env=env,
                                        capture_output=True, timeout=10)
                self.assertEqual(result.returncode, code)
                self.assertEqual(json.loads(capture.read_text()), args)
                row = json.loads(log.read_text())
                self.assertEqual(row['arguments'], args)
                self.assertEqual(row['exit_code'], code)
                self.assertEqual(row['ir']['bytes'], module.stat().st_size)
                self.assertEqual(row['ir']['sha256'], sha(module))
                if code >= 0:
                    self.assertEqual(result.stdout, b'compiler output\n')
                    self.assertEqual(result.stderr, b'compiler error\n')
            self.assertEqual(dict(os.environ), before)

    def test_output_and_reference_statistics_are_checked(self):
        with patch.object(campaign, 'run_process', return_value=({}, b'expected\n', b'warning')):
            with self.assertRaises(ValueError):
                campaign.execute([], Path('.'), {}, Path('log'), 'expected\n')
        stats = dict(instructions=1, maximum_call_frames=1, maximum_allocation_frames=1,
                     maximum_live_values=0, maximum_heap_bytes=0, maximum_live_registers=1)
        valid = dict(success=True, output='42\n', statistics=stats)
        with patch.object(campaign, 'execute', return_value=({}, json.dumps(valid).encode())):
            self.assertEqual(campaign.reference('rava', 'input', Path('.'), {}, '42\n')['statistics'], stats)
        for kind in ('output', 'missing', 'invalid'):
            changed = copy.deepcopy(valid)
            if kind == 'output': changed['output'] = 'wrong'
            elif kind == 'missing': del changed['statistics']['maximum_live_values']
            else: changed['statistics']['instructions'] = 0
            with patch.object(campaign, 'execute', return_value=({}, json.dumps(changed).encode())):
                with self.assertRaises((ValueError, KeyError)):
                    campaign.reference('rava', 'input', Path('.'), {}, '42\n')

    def test_expected_budget_failure_is_retained_and_environment_unchanged(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            (folder / 'stdout.log').write_text('')
            evidence = dict(reason='runtime.limit', facts=[dict(value=dict(
                kind='budget', name='execution step', maximum=1, observed=2))])
            document = dict(success=False, diagnostics=[dict(code='E_RUNTIME', explanation=evidence)])
            (folder / 'stderr.log').write_text(json.dumps(document))
            env = dict(SENTINEL='retained', RAVA_MAX_STEPS='999', RAVA_DIAGNOSTICS_FORMAT='human')
            failure = ProcessFailure(dict(status='failed', exit_code=70))
            with patch.object(campaign, 'run_process', side_effect=failure) as run:
                result = campaign.boundary(['fixture'], folder, env)
                self.assertEqual(run.call_args.args[2]['RAVA_MAX_STEPS'], '1')
                self.assertEqual(run.call_args.args[2]['RAVA_DIAGNOSTICS_FORMAT'], 'json')
                self.assertEqual(result['diagnostics'], document)
            self.assertEqual(env, dict(SENTINEL='retained', RAVA_MAX_STEPS='999', RAVA_DIAGNOSTICS_FORMAT='human'))
            native = dict(code='E_HOST_RUNTIME', explanation=evidence)
            (folder / 'stderr.log').write_text(json.dumps(native))
            with patch.object(campaign, 'run_process', side_effect=failure):
                self.assertEqual(campaign.boundary(['fixture'], folder, env)['diagnostics'], native)
            for changed in [dict(code='E_RUNTIME'), dict(code='E_LIMIT'),
                            dict(code='E_RUNTIME', explanation={**evidence, 'reason': 'runtime.invariant'}),
                            dict(code='E_RUNTIME', explanation=dict(reason='runtime.limit', facts=[
                                dict(value=dict(kind='budget', name='heap', maximum=1, observed=2))]))]:
                (folder / 'stderr.log').write_text(json.dumps(changed))
                with patch.object(campaign, 'run_process', side_effect=failure), self.assertRaises(ValueError):
                    campaign.boundary(['fixture'], folder, env)
            with patch.object(campaign, 'run_process', return_value=({}, b'', b'')), self.assertRaises(ValueError):
                campaign.boundary(['fixture'], folder, env)

    def test_build_requires_both_stages_and_preserves_environment(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            env = dict(SENTINEL='retained', RAVA_RUNTIME_LIB='original')
            stages = [dict(exit_code=0, ir=dict(bytes=123)), dict(exit_code=0)]
            log = folder / 'clang.jsonl'
            log.write_text('\n'.join(map(json.dumps, stages)))
            with patch.object(campaign, 'execute', return_value=({}, b'{"native_optimization":"-O0"}')) as execute:
                result = campaign.build('compiler', 'runtime', 'source', 'executable', folder, env, 'clang', 'wrapper')
                self.assertEqual(result['ir_bytes'], 123)
                self.assertEqual(execute.call_args.args[2]['RAVA_RUNTIME_LIB'], 'runtime')
            self.assertEqual(env, dict(SENTINEL='retained', RAVA_RUNTIME_LIB='original'))
            log.write_text(json.dumps(stages[0]))
            with patch.object(campaign, 'execute', return_value=({}, b'{"native_optimization":"-O0"}')):
                with self.assertRaises(ValueError):
                    campaign.build('compiler', 'runtime', 'source', 'executable', folder, env, 'clang', 'wrapper')
            with patch.object(campaign, 'execute', return_value=({}, b'{"native_optimization":"-O2"}')):
                with self.assertRaises(ValueError):
                    campaign.build('compiler', 'runtime', 'source', 'executable', folder, env, 'clang', 'wrapper')

    def test_complete_adapter_keeps_all_cases_and_alternates_samples(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            output = root / 'attempt'; output.mkdir()
            compiler, runtime, scaling_path = [root / name for name in ('rava', 'runtime', 'scaling')]
            for path in (compiler, runtime, scaling_path): path.write_bytes(path.name.encode())
            examples = root / 'examples/native'; examples.mkdir(parents=True)
            for name in ('answer', 'tail-sum', 'record-counter'):
                (examples / f'{name}.rava').write_text('fixture')
            args = type('Arguments', (), dict(source_manifest=None, compiler=compiler, runtime=runtime,
                        scaling_report=scaling_path, baseline_pair=root, baseline_review=root / 'review'))()
            measured = dict(status='passed', elapsed_ns=10_000_000, peak_rss_bytes=10_000_000)
            requests = []
            def execute(command, cwd, env, path, expected=None, timeout=180):
                self.assertNotIn('RAVA_MAX_STEPS', env)
                requests.append(path)
                if len(command) > 1 and command[1] == 'check':
                    return measured, b'{"success":true}'
                if len(command) > 1 and command[1] == 'explain':
                    folder = Path(command[2]).parent.name
                    helpers = int(folder.split('-')[1]) if folder.startswith('nominals-') else int(folder != 'native')
                    return measured, json.dumps(explain(helpers)).encode()
                return measured, expected.encode()
            def build(compiler, runtime, source, executable, folder, env, clang, wrapper):
                executable.write_bytes(b'fixture')
                size = int(folder.name.split('-')[1]) if folder.name.startswith('repeated-') else 1
                return dict(process=measured, ir_bytes=100 * size, clang=[])
            def reference(compiler, source, folder, env, expected):
                size = int(folder.name.split('-')[1]) if folder.name.startswith(('sort-', 'unique-')) else 1
                return dict(process=measured, statistics=dict(instructions=size * size))
            source = dict(commit='candidate', files={})
            scale = dict(sha256=sha(scaling_path))
            report = {}
            with contextlib.ExitStack() as stack:
                for name, value in [('ROOT', root)]: stack.enter_context(patch.object(campaign, name, value))
                for name, value in [('source_identity', source), ('baseline_identity', dict(commit='baseline')),
                                    ('scaling_identity', scale), ('text_command', 'fixture'), ('boundary', dict(limit=True))]:
                    stack.enter_context(patch.object(campaign, name, return_value=value))
                stack.enter_context(patch.object(campaign.shutil, 'which', return_value=sys.executable))
                stack.enter_context(patch.object(campaign, 'execute', side_effect=execute))
                stack.enter_context(patch.object(campaign, 'build', side_effect=build))
                stack.enter_context(patch.object(campaign, 'reference', side_effect=reference))
                stack.enter_context(patch.dict(os.environ, RAVA_MAX_STEPS='999'))
                # Synthetic sorting measurements retain the fixed N log N guard.
                original_reference = reference
                def bounded_reference(*args):
                    value = original_reference(*args)
                    if args[2].name.startswith('sort-'):
                        value['statistics']['instructions'] = int(args[2].name.split('-')[1]) * 10
                    return value
                with patch.object(campaign, 'reference', side_effect=bounded_reference):
                    campaign.campaign(args, output, report)
            self.assertEqual(sum(map(len, report['rows'].values())), 12)
            self.assertEqual(len(report['ordinary']), 3)
            self.assertEqual(list(output.rglob('native')), [])
            for row in report['ordinary']:
                actual = [path.parent.name for path in requests
                          if path.name.startswith('sample-') and path.parent.parent.name == row['name']]
                expected = [variant for index in range(9)
                            for variant in (('baseline', 'candidate') if index % 2 == 0 else ('candidate', 'baseline'))]
                self.assertEqual(actual, expected)
                self.assertTrue(all(len(part['samples']) == 9 for part in row['variants'].values()))

    def test_failed_setup_retains_profiles_and_does_not_reuse_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = ['--output', str(root / 'attempt'), '--compiler', str(root / 'missing-rava'),
                    '--runtime', str(root / 'missing-runtime'), '--candidate-profile', 'release',
                    '--baseline-pair', str(root / 'missing-pair'), '--baseline-profile', 'dev',
                    '--baseline-review', str(root / 'missing-review'),
                    '--scaling-report', str(root / 'missing-scaling')]
            before = dict(os.environ)
            with patch.object(campaign, 'source_identity', return_value=dict(commit='candidate')):
                with contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(campaign.main(args), 1)
            report = json.loads((root / 'attempt/report.json').read_text())
            self.assertEqual(report['status'], 'failed')
            self.assertEqual(report['profiles'], dict(baseline='dev', candidate='release', native='-O0'))
            self.assertEqual(report['bounds'], campaign.BOUNDS)
            original = (root / 'attempt/report.json').read_bytes()
            with self.assertRaises(FileExistsError):
                campaign.main(args)
            self.assertEqual((root / 'attempt/report.json').read_bytes(), original)
            self.assertEqual(dict(os.environ), before)


if __name__ == '__main__':
    unittest.main()
