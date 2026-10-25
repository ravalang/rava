import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import gate


def git_repository(root, files):
    for name, text in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    subprocess.run(['git', 'init', '-q'], cwd=root, check=True)
    subprocess.run(['git', 'add', '-A'], cwd=root, check=True)
    subprocess.run(['git', '-c', 'user.email=gate@test', '-c', 'user.name=gate', 'commit', '-q', '-m', 'fixture'],
                   cwd=root, check=True)


class Exclusions(unittest.TestCase):
    def test_rust_data_keeps_named_fixtures_and_directory_scans_only(self):
        files = dict.fromkeys(['site/app/page.tsx', 'examples/a/main.rava',
                              'examples/b/main.rava', 'fixtures/a.json',
                              'fixtures/b.json', 'stdlib/modules.json'], 'original')
        selected = gate.narrow(files, {'examples/a', 'fixtures/a.json'},
                               roots=gate.RUST_EXCLUDED, sources=True)
        original = gate.digest_files(files, selected.include)
        for name in ['site/app/page.tsx', 'examples/b/main.rava', 'fixtures/b.json']:
            self.assertEqual(original, gate.digest_files({**files, name: 'changed'}, selected.include))
        for name in ['examples/a/main.rava', 'fixtures/a.json', 'stdlib/modules.json']:
            self.assertNotEqual(original, gate.digest_files({**files, name: 'changed'}, selected.include))
        for literal in ['fixtures', '../../fixtures/{case}.json']:
            broad = gate.narrow(files, {literal}, roots=gate.RUST_EXCLUDED, sources=True)
            self.assertTrue(broad.include('fixtures/a.json'))
            self.assertTrue(broad.include('fixtures/b.json'))

    def test_rust_data_root_words_and_split_directory_paths_remain_conservative(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            git_repository(root, {
                'crates/a/src/lib.rs': 'let path = root.join("fixtures").join(name);\n'
                                       'let page = root.join("site").join(section);\n'
                                       'let examples = root.join("examples");\n',
                'fixtures/a.json': '{}', 'site/data/a.json': '{}',
                'examples/a/main.rava': 'def main() ret Bool =\n  return true\n',
            })
            files = gate.tracked_files(root)
            selected = gate.narrow(files, gate.rust_literals(root, files),
                                   roots=gate.RUST_EXCLUDED, sources=True)
            for name in ['fixtures/a.json', 'site/data/a.json', 'examples/a/main.rava']:
                self.assertTrue(selected.include(name), name)

    files = dict.fromkeys(['docs/notes/a.jsonl', 'docs/design/107.md', 'docs/spec/v0.1/SPEC.md',
                           'docs/records/fixtures/x.json', 'tools/check.py', 'crates/c/src/lib.rs',
                           'crates/c/tests/support/host.rs', 'tools/coverage.json',
                           'docs/guides/RELEASE.md', 'docs/records/LEDGER.json'], 'h')

    def test_dialogue_and_notes_are_excluded_unless_named(self):
        narrowing = gate.narrow(self.files, set())
        self.assertFalse(narrowing.include('docs/notes/a.jsonl'))
        self.assertFalse(narrowing.include('docs/design/107.md'))
        self.assertTrue(narrowing.include('docs/spec/v0.1/SPEC.md'))
        self.assertFalse(narrowing.include('docs/records/fixtures/x.json'))
        named = gate.narrow(self.files, {'docs/guides/RELEASE.md', '../../docs/notes', 'docs/records/fixtures'})
        self.assertTrue(named.include('docs/guides/RELEASE.md'))
        self.assertTrue(named.include('docs/notes/a.jsonl'))
        self.assertTrue(named.include('docs/records/fixtures/x.json'))

    def test_markdown_glob_keeps_every_note(self):
        self.assertTrue(gate.narrow(self.files, {'docs/**/*.md'}).include('docs/design/107.md'))

    def test_stage_roots_are_kept_when_its_code_names_them(self):
        excluded = gate.narrow(self.files, {'crates/x'}, roots=gate.RUST_EXCLUDED, sources=True)
        self.assertFalse(excluded.include('tools/check.py'))
        self.assertFalse(excluded.include('tools/coverage.json'))
        self.assertFalse(excluded.include('crates/c/src/lib.rs'))
        kept = gate.narrow(self.files, {'../../tools/coverage.json', 'tests/support/host.rs'},
                           roots=gate.RUST_EXCLUDED, sources=True)
        self.assertTrue(kept.include('tools/coverage.json'))
        self.assertFalse(kept.include('docs/records/LEDGER.json'))
        self.assertTrue(kept.include('crates/c/tests/support/host.rs'))
        self.assertFalse(kept.include('crates/c/src/lib.rs'))
        self.assertEqual(kept.kept_roots, [])
        whole = gate.narrow(self.files, {'tools/'}, roots=gate.RUST_EXCLUDED, sources=True)
        self.assertEqual(whole.kept_roots, ['tools/'])

    def test_the_publication_check_keys_every_note(self):
        narrowing = gate.narrow(self.files, {'docs/', '*.md'})
        self.assertTrue(narrowing.include('docs/design/107.md'))
        self.assertTrue(narrowing.include('docs/notes/a.jsonl'))
        self.assertTrue(narrowing.include('docs/records/LEDGER.json'))

    def test_bare_folder_words_count_only_in_workspace_path_context(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            files = {'crates/a/src/lib.rs': 'const FAMILY: &str = "tools";\n',
                     'crates/b/src/lib.rs': 'let p = root.join("tools");\n'}
            git_repository(root, files)
            self.assertNotIn('tools', gate.rust_literals(root, {'crates/a/src/lib.rs': 'h'}))
            self.assertIn('tools', gate.rust_literals(root, {'crates/b/src/lib.rs': 'h'}))


    def test_module_path_attribute_does_not_restore_unrelated_test_sources(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = 'crates/host/src/lib.rs'
            test = 'crates/compiler/src/tests.rs'
            git_repository(root, {
                source: '#[path = "tests.rs"]\nmod tests;\n',
                'crates/host/src/tests.rs': '#[test] fn works() {}\n',
                test: '#[test] fn other() {}\n',
            })
            files = gate.tracked_files(root)
            literals = gate.rust_literals(root, files)
            self.assertNotIn('tests.rs', literals)
            include = gate.narrow(files, literals, roots=gate.RUST_EXCLUDED, sources=True).include
            before = gate.digest_files(files, include)
            (root / test).write_text('#[test] fn corrected() {}\n')
            self.assertEqual(before, gate.digest_files(gate.tracked_files(root), include))

    def test_runtime_read_of_module_filename_still_invalidates_data(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = 'crates/host/src/lib.rs'
            fixture = 'crates/host/src/tests.rs'
            git_repository(root, {
                source: '#[path = "tests.rs"]\nmod tests;\n'
                        'fn read() { std::fs::read("tests.rs").unwrap(); }\n',
                fixture: 'original fixture',
            })
            files = gate.tracked_files(root)
            literals = gate.rust_literals(root, files)
            self.assertIn('tests.rs', literals)
            include = gate.narrow(files, literals, roots=gate.RUST_EXCLUDED, sources=True).include
            before = gate.digest_files(files, include)
            (root / fixture).write_text('changed fixture')
            self.assertNotEqual(before, gate.digest_files(gate.tracked_files(root), include))

    def test_nonstandalone_path_syntax_keeps_the_conservative_guard(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = 'crates/host/src/lib.rs'
            git_repository(root, {source: '#[path = "tests.rs"] mod tests;\n'})
            self.assertIn('tests.rs', gate.rust_literals(root, {source: 'h'}))


class Closure(unittest.TestCase):
    def test_imports_and_launched_scripts_form_the_closure(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            files = {'tools/test_a.py': 'import b\nfrom pkg import mod\n',
                     'tools/b.py': 'from c import value\nRUN = "tools/launched.py"\n',
                     'tools/c.py': 'value = 1\n', 'tools/launched.py': '', 'tools/unrelated.py': '',
                     'tools/pkg/__init__.py': '', 'tools/pkg/mod.py': 'from .inner import x\n',
                     'tools/pkg/inner.py': 'x = 1\n'}
            git_repository(root, files)
            closure = gate.python_closure(root, root / 'tools/test_a.py', files)
            self.assertEqual(closure, {'tools/test_a.py', 'tools/b.py', 'tools/c.py', 'tools/launched.py',
                                       'tools/pkg/__init__.py', 'tools/pkg/mod.py', 'tools/pkg/inner.py'})
            self.assertTrue(gate.foreign_python('tools/unrelated.py', closure))

    def test_fixed_dynamic_imports_resolve_like_imports(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            files = {'tools/test_a.py': 'X = __import__("helper").VALUE\n', 'tools/helper.py': 'VALUE = 1\n'}
            git_repository(root, files)
            self.assertEqual(gate.python_closure(root, root / 'tools/test_a.py', files),
                             {'tools/test_a.py', 'tools/helper.py'})

    def test_dynamic_imports_disable_narrowing(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            files = {'tools/test_a.py': 'import importlib\nname = "x"\nimportlib.import_module(name)\n'}
            git_repository(root, files)
            self.assertIsNone(gate.python_closure(root, root / 'tools/test_a.py', files))


class Keys(unittest.TestCase):
    def test_build_jobs_and_temporary_paths_are_not_key_material(self):
        base = {name: value for name, value in os.environ.items() if name not in ('CARGO_BUILD_JOBS', 'TMPDIR')}
        with tempfile.TemporaryDirectory() as first_tmp, tempfile.TemporaryDirectory() as second_tmp:
            first = gate.key_environment({**base, 'CARGO_BUILD_JOBS': '1', 'TMPDIR': first_tmp})
            second = gate.key_environment({**base, 'CARGO_BUILD_JOBS': '6', 'TMPDIR': second_tmp})
        self.assertEqual(first, second)
        self.assertNotEqual(first['SDKROOT'], gate.key_environment({**base, 'SDKROOT': '/other'})['SDKROOT'])

    def test_library_product_keys_ignore_unrelated_rust_and_bind_helpers(self):
        scripts = Path(__file__).resolve().parent
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            names = ('check_stdlib.py', 'check_e02.py', 'benchmark.py',
                     'owned_process.py', 'native_cases.py', 'process_measurement.py')
            sources = {'tools/' + name: (scripts/name).read_text() for name in names}
            sources['crates/example/tests/unrelated.rs'] = 'fn unaffected() {}\n'
            git_repository(root, sources)
            instance = gate.Gate(root, gate.Store(root/'store'), False, {})
            for script in ('check_stdlib.py', 'check_e02.py'):
                stage = gate.Stage(script, ['python', 'tools/'+script], 'keyed', 'product', script='tools/'+script)
                files = gate.tracked_files(root)
                closure = gate.python_closure(root, root/'tools'/script, files)
                self.assertNotIn('cargo', gate.python_literals(root/name for name in closure))
                first = instance.stage_key(stage, files, {}, {'rava':'original'})[0]
                changed = {**files, 'crates/example/tests/unrelated.rs':'changed'}
                self.assertEqual(first, instance.stage_key(stage, changed, {}, {'rava':'original'})[0])
                self.assertNotEqual(first, instance.stage_key(stage, files, {}, {'rava':'changed'})[0])
                helper = {**files, 'tools/owned_process.py':'changed'}
                self.assertNotEqual(first, instance.stage_key(stage, helper, {}, {'rava':'original'})[0])

    def test_test_threads_change_only_rust_keys(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            git_repository(root, {'tools/check_x.py': 'print(1)\n', 'README.md': 'x\n'})
            files = gate.tracked_files(root)
            environment = {'rustc': 'host: aarch64-apple-darwin\n'}
            keys = []
            for threads in ('1', '6'):
                instance = gate.Gate(root, gate.Store(root / 'store'), False, {'RUST_TEST_THREADS': threads})
                stage = gate.Stage('check', ['python', 'tools/check_x.py'], 'keyed', script='tools/check_x.py')
                runner = instance.runner_environment(files, environment, root / 'events')
                keys.append((instance.stage_key(stage, files, environment, {})[0],
                             runner['RAVA_GATE_KEY_ENVIRONMENT']))
            self.assertEqual(keys[0][0], keys[1][0])
            self.assertNotEqual(keys[0][1], keys[1][1])


class StoredResults(unittest.TestCase):
    def test_saved_results_reuse_only_with_intact_logs(self):
        with tempfile.TemporaryDirectory() as directory:
            store = gate.Store(Path(directory) / 'store')
            output = Path(directory) / 'report.json'
            output.write_text('{}')
            store.save('stage:a', 'k' * 64, {'commit': 'c'}, b'log', [('target/report.json', output)])
            self.assertEqual(store.lookup('stage:a', 'k' * 64)['commit'], 'c')
            self.assertIsNone(store.lookup('stage:a', 'z' * 64))
            store.save('stage:a', 'k' * 64, {'commit': 'second'}, b'other')
            self.assertEqual(store.lookup('stage:a', 'k' * 64)['commit'], 'c')
            (store.entry('stage:a', 'k' * 64) / 'log.txt').write_bytes(b'altered')
            self.assertIsNone(store.lookup('stage:a', 'k' * 64))

    def test_report_outputs_include_the_qualification_files_it_names(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            logs = root / 'target/qualification/e02-processes-x/0000'
            logs.mkdir(parents=True)
            (logs / 'stdout.log').write_text('out')
            report = root / 'target/qualification/e02.json'
            report.write_text(json.dumps({'processes': [{'log': str(logs)}], 'other': '/elsewhere'}))
            names = [relative for relative, _ in gate.report_outputs(root, report)]
            self.assertEqual(names, ['target/qualification/e02.json',
                                     'target/qualification/e02-processes-x/0000/stdout.log'])


class Reuse(unittest.TestCase):
    def test_keyed_stage_runs_once_and_restores_its_report(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / 'repo'
            root.mkdir()
            script = ('import json, pathlib, sys\n'
                      'pathlib.Path("count").open("a").write("x")\n'
                      'pathlib.Path(sys.argv[1]).parent.mkdir(parents=True, exist_ok=True)\n'
                      'pathlib.Path(sys.argv[1]).write_text(json.dumps({"status": "passed"}))\n')
            git_repository(root, {'tools/check_fake.py': script})
            store = gate.Store(Path(directory) / 'store')
            files = gate.tracked_files(root)
            statuses = []
            for _ in range(2):
                instance = gate.Gate(root, store, False, dict(os.environ))
                stage = gate.Stage('fake', [sys.executable, 'tools/check_fake.py', 'target/qualification/fake.json'],
                                   'keyed', 'product', script='tools/check_fake.py',
                                   report='target/qualification/fake.json')
                self.assertTrue(instance.execute(stage, files, {}, {'rava': 'h'}))
                statuses.append(stage.status)
                (root / 'target/qualification/fake.json').unlink()
            self.assertEqual(statuses, ['ran', 'reused'])
            self.assertEqual((root / 'count').read_text(), 'x')
            instance.execute(stage, files, {}, {'rava': 'h'})
            self.assertTrue((root / 'target/qualification/fake.json').is_file())
            changed = gate.Gate(root, store, False, dict(os.environ))
            stage = gate.Stage('fake', stage.command, 'keyed', 'product', script='tools/check_fake.py',
                               report='target/qualification/fake.json')
            changed.execute(stage, files, {}, {'rava': 'different'})
            self.assertEqual(stage.status, 'ran')

    def test_runner_replays_a_passed_executable_and_reruns_failures(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            counter = root / 'count'
            for name, code in (('passing', 0), ('failing', 1)):
                executable = root / name
                executable.write_text(f'#!/bin/sh\nprintf x >> {counter}\n'
                                      f'echo "test result: ok. 1 passed; 0 failed"\nexit {code}\n')
                executable.chmod(0o755)
            env = {**os.environ, 'RAVA_GATE_ROOT': str(root), 'RAVA_GATE_STORE': str(root / 'store'),
                   'RAVA_GATE_DATA': 'd', 'RAVA_GATE_KEY_ENVIRONMENT': 'e', 'RAVA_GATE_COMMIT': 'c',
                   'RAVA_GATE_EVENTS': str(root / 'events')}
            runner = [sys.executable, '-B', str(Path(gate.__file__).with_name('gate_runner.py'))]
            outputs = [subprocess.run(runner + [str(root / 'passing')], cwd=root, env=env,
                                      capture_output=True, text=True) for _ in range(2)]
            self.assertTrue(all(o.returncode == 0 and 'test result: ok' in o.stdout for o in outputs))
            for _ in range(2):
                self.assertEqual(subprocess.run(runner + [str(root / 'failing')], cwd=root, env=env,
                                                capture_output=True).returncode, 1)
            self.assertEqual(counter.read_text(), 'xxx')
            events = [json.loads(line)['status'] for line in (root / 'events').read_text().splitlines()]
            self.assertEqual(events, ['ran', 'reused', 'failed', 'failed'])


class PublicationStage(unittest.TestCase):
    def stage(self, root):
        return next(stage for stage in gate.stages(root, 'python3') if stage.name == 'export-check')

    def test_the_private_check_runs_when_present_and_the_public_check_otherwise(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            public = self.stage(root)
            self.assertEqual(public.script, 'tools/published_citations.py')
            self.assertEqual(public.command[-2:], ['--root', '{root}'])
            (root / 'publication').mkdir()
            (root / 'publication/check_private.py').write_text('')
            private = self.stage(root)
            self.assertEqual(private.script, 'publication/check_private.py')
            self.assertEqual(private.command[-1], '--fresh-export')
            self.assertEqual((public.mode, private.mode), ('keyed', 'keyed'))


class ProductArtifactStability(unittest.TestCase):
    def test_cargo_preparation_waits_for_frozen_product_checks(self):
        import io
        import threading
        import time
        from unittest.mock import patch

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            git_repository(root, {'source': 'fixture'})
            target = root / 'target'
            (target / 'debug').mkdir(parents=True)
            for name in gate.PRODUCT:
                (target / 'debug' / name).write_bytes(b'original artifact')
            compiler = target / 'debug' / 'rava'
            frozen = threading.Event()
            observed = []

            class FixtureGate(gate.Gate):
                def runner_environment(self, files, environment, events):
                    return {}

                def execute(self, stage, files, environment, products, env=None):
                    passed = True
                    if stage.name == 'frozen-product':
                        before = compiler.read_bytes()
                        frozen.set()
                        time.sleep(0.05)
                        passed = compiler.read_bytes() == before
                        observed.append('frozen-finished')
                    elif stage.name == 'complete-programs':
                        assert frozen.wait(1)
                        observed.append('cargo-preparation')
                        compiler.write_bytes(b'refreshed Cargo artifact')
                    stage.status = 'ran' if passed else 'failed'
                    return passed

            stages = [gate.Stage(name, [], 'always', 'always') for name in
                      ('python-version', 'editor', 'build', 'fmt', 'clippy', 'rust-test-build',
                       'rust-test', 'rust-doc', 'launch-capture')]
            stages.extend(gate.Stage(name, [], 'keyed', 'product') for name in
                          ('frozen-product', 'complete-programs'))
            output = io.TextIOWrapper(io.BytesIO())
            with patch.object(gate, 'stages', return_value=stages), \
                 patch.object(gate, 'key_environment', return_value={}), \
                 patch.object(gate.sys, 'stdout', output):
                result = FixtureGate(root, gate.Store(root / 'store'), False,
                                     {'CARGO_TARGET_DIR': str(target)}).run()
            self.assertEqual(result, 0)
            self.assertEqual(observed, ['frozen-finished', 'cargo-preparation'])


if __name__ == '__main__':
    unittest.main()
