"""Cargo artifact identity and owned execution for the complete-program harness."""
import json
import os
from pathlib import Path
import signal
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

import complete_programs as complete
from test_process_settlement import running


class MeetingHarnessTests(unittest.TestCase):
    def test_application_environment_preserves_selected_sdk_and_absence(self):
        for sdk in [None, '', '/selected SDK/root']:
            inherited = {'RAVA_CLANG': '/selected toolchain/clang'}
            if sdk is not None:
                inherited['SDKROOT'] = sdk
            with self.subTest(sdk=sdk), patch.dict(os.environ, inherited, clear=True):
                cargo, application = complete.environments(Path('/runtime archive.a'))
            self.assertEqual(cargo.get('SDKROOT'), sdk)
            self.assertEqual(application.get('SDKROOT'), sdk)
            self.assertEqual('SDKROOT' in cargo, sdk is not None)
            self.assertEqual('SDKROOT' in application, sdk is not None)
            self.assertEqual(application['RAVA_CLANG'], inherited['RAVA_CLANG'])
            self.assertEqual(application['RAVA_RUNTIME_LIB'], '/runtime archive.a')
            self.assertEqual(application['CARGO_NET_OFFLINE'], 'true')

    def artifact(self, root, executable):
        return {
            'reason': 'compiler-artifact',
            'manifest_path': str(root / 'crates/rava-cli/Cargo.toml'),
            'target': {'name': 'service_workflows', 'kind': ['test']},
            'profile': {'test': True},
            'executable': str(executable),
        }

    def log(self, *messages, success=True):
        return '\n'.join(json.dumps(message) for message in [
            *messages, {'reason': 'build-finished', 'success': success}])

    def executable(self, root, body='pass'):
        executable = root / 'exact executable with spaces'
        executable.write_text(f'#!{sys.executable}\n{body}\n')
        executable.chmod(0o700)
        return executable

    def test_build_environment_preserves_cargo_identity_and_compiler_settings(self):
        inherited = {
            'PATH': '/bin', 'CARGO_MANIFEST_DIR': '/repo/xtask',
            'CARGO_PKG_NAME': 'xtask', 'CARGO_PKG_VERSION_PATCH': '1',
            'RUSTFLAGS': '-C target-cpu=native', 'RUSTC_WRAPPER': '/compiler-wrapper',
            'CARGO_TARGET_DIR': '/target with spaces', 'CARGO_BUILD_JOBS': '1',
            'RAVA_OPENAI_KEY': 'fixture-secret', 'CARGO_NET_OFFLINE': 'false',
        }
        with patch.dict(os.environ, inherited, clear=True):
            cargo, application = complete.environments(Path('/runtime.a'))
        self.assertEqual(cargo, {**inherited, 'CARGO_NET_OFFLINE': 'true'})
        self.assertEqual(application['CARGO_TARGET_DIR'], inherited['CARGO_TARGET_DIR'])
        self.assertEqual(application['CARGO_BUILD_JOBS'], '1')
        self.assertEqual(application['RAVA_RUNTIME_LIB'], '/runtime.a')
        for name in ['CARGO_MANIFEST_DIR', 'CARGO_PKG_NAME', 'RUSTFLAGS',
                     'RUSTC_WRAPPER', 'RAVA_OPENAI_KEY']:
            self.assertNotIn(name, application)

    def test_selects_exact_manifest_and_test_artifact(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            executable = self.executable(root)
            selected = self.artifact(root, executable)
            foreign = {**selected, 'manifest_path': str(root / 'other/Cargo.toml')}
            library = {**selected, 'target': {'name': 'service_workflows', 'kind': ['lib']}}
            log = '   Finished test profile\n' + self.log(foreign, library, selected)
            self.assertEqual(complete.meeting_executable(log, root), executable)

    def test_missing_duplicate_or_unsuccessful_artifacts_fail(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            executable = self.executable(root)
            selected = self.artifact(root, executable)
            for log in [self.log(), self.log(selected, selected),
                        self.log(selected, success=False), json.dumps(selected),
                        self.log({**selected, 'executable': None}),
                        self.log({**selected, 'profile': {'test': False}}),
                        '{broken cargo json\n' + self.log(selected)]:
                with self.subTest(log=log), self.assertRaises(ValueError):
                    complete.meeting_executable(log, root)

    def test_missing_relative_or_nonexecutable_paths_fail(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            executable = self.executable(root)
            executable.chmod(0o600)
            for path in [executable, root / 'absent', Path('relative-test')]:
                with self.subTest(path=path), self.assertRaises(ValueError):
                    complete.meeting_executable(self.log(self.artifact(root, path)), root)

    def test_preparation_and_real_execution_have_separate_unchanged_bounds(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            rows = [{'case': case, 'engine': engine, 'status': 'passed',
                     'source_sha256': ['source identity']}
                    for case in complete.MEETING_CASES for engine in ['reference', 'native']]
            executable = self.executable(root, f'''
import json, os, sys
from pathlib import Path
assert sys.argv[1:] == [{complete.MEETING_TEST!r}, '--exact']
assert 'CARGO_MANIFEST_DIR' not in os.environ
assert 'RAVA_OPENAI_KEY' not in os.environ
Path(os.environ['RAVA_COMPLETE_MEETING_EVIDENCE']).write_text(
    '\\n'.join(json.dumps(row) for row in {rows!r}) + '\\n')
''')
            build_log = self.log(self.artifact(root, executable))
            real_execute = complete.execute_process
            observed = []

            def prepare_then_execute(command, log, cwd, environment, timeout, scope=None):
                observed.append((command, environment, timeout))
                if command[0] == 'cargo':
                    log.write_text(build_log)
                    return 0, False
                return real_execute(command, log, cwd, environment, timeout, scope)

            with patch.dict(os.environ, {'CARGO_MANIFEST_DIR': '/xtask',
                                          'RAVA_OPENAI_KEY': 'fixture-secret'}):
                cargo, application = complete.environments(root / 'runtime.a')
            record = {}
            with patch.object(complete, 'execute_process', side_effect=prepare_then_execute):
                actual = complete.run_meeting_harness(root, root, cargo, application, record)
            self.assertEqual(actual, rows)
            self.assertEqual(len(actual), 8)
            self.assertEqual([row[2] for row in observed], [180, 180])
            self.assertIn('--no-run', observed[0][0])
            self.assertIn('--workspace', observed[0][0])
            self.assertIn('--all-targets', observed[0][0])
            self.assertNotIn('-p', observed[0][0])
            self.assertIn('--frozen', observed[0][0])
            self.assertIn('--message-format=json', observed[0][0])
            self.assertEqual(observed[0][1]['CARGO_MANIFEST_DIR'], '/xtask')
            self.assertEqual(observed[1][0], [str(executable), complete.MEETING_TEST, '--exact'])
            self.assertEqual(record['meeting_harness']['executable_sha256'], complete.sha(executable))
            self.assertEqual(record['meeting_harness_build']['executable_sha256'], complete.sha(executable))
            self.assertFalse(record['meeting_harness']['timed_out'])

    def test_failed_preparation_never_executes_test(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            record = {}
            handlers = {number: signal.getsignal(number)
                        for number in (signal.SIGINT, signal.SIGTERM)}

            def fail(command, log, cwd, environment, timeout, scope=None):
                log.write_text('fixture build failed')
                return 1, False

            with patch.object(complete, 'execute_process', side_effect=fail) as execute:
                with self.assertRaisesRegex(RuntimeError, 'fixture build failed'):
                    complete.run_meeting_harness(root, root, {}, {}, record)
            self.assertEqual(execute.call_count, 1)
            self.assertNotIn('meeting_harness', record)
            self.assertEqual(record['meeting_harness_build']['exit_code'], 1)
            self.assertEqual(handlers, {number: signal.getsignal(number) for number in handlers})

    def test_timeout_is_failure_even_after_successful_direct_child_exit(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            row = {}

            def interrupted(command, log, cwd, environment, timeout, scope=None):
                log.write_text('partial fixture log')
                return 0, True

            with patch.object(complete, 'execute_process', side_effect=interrupted):
                with self.assertRaisesRegex(TimeoutError, '180 seconds'):
                    complete.logged_harness_stage(['fixture'], root / 'log', root, {}, row)
            self.assertEqual(row['log'], 'partial fixture log')
            self.assertTrue(row['timed_out'])

    def test_logged_execution_settles_term_ignoring_descendant_after_leader_exit(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            ready = root / 'descendant'
            child = (
                'import os,signal,time;from pathlib import Path;'
                'signal.signal(signal.SIGTERM,signal.SIG_IGN);'
                f'Path({str(ready)!r}).write_text(str(os.getpid()));time.sleep(60)')
            parent = f'''
import subprocess, sys, time
from pathlib import Path
subprocess.Popen([sys.executable, '-c', {child!r}])
ready = Path({str(ready)!r})
end = time.monotonic() + 5
while not ready.exists() and time.monotonic() < end:
    time.sleep(0.005)
assert ready.exists()
'''
            descendant = None
            try:
                row = {}
                complete.logged_harness_stage(
                    [sys.executable, '-c', parent], root / 'log', root, os.environ.copy(), row)
                descendant = int(ready.read_text())
                end = time.monotonic() + 3
                while running(descendant) and time.monotonic() < end:
                    time.sleep(0.01)
                self.assertFalse(running(descendant))
                self.assertEqual(row['exit_code'], 0)
                self.assertFalse(row['timed_out'])
            finally:
                if descendant is None and ready.exists():
                    descendant = int(ready.read_text())
                if descendant is not None and running(descendant):
                    os.kill(descendant, signal.SIGKILL)


if __name__ == '__main__':
    unittest.main()
