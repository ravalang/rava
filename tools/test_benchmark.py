"""Observable measurement and retained-failure contracts."""
import errno
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import benchmark as b
import process_measurement as measurement


class BenchmarkTests(unittest.TestCase):
    def test_environment_preserves_selected_sdk_and_absence(self):
        for sdk in [None, '', '/selected SDK/root']:
            inherited = {'RAVA_CLANG': '/selected toolchain/clang'}
            if sdk is not None:
                inherited['SDKROOT'] = sdk
            with self.subTest(sdk=sdk), patch.dict(os.environ, inherited, clear=True):
                environment = b.clean_env()
            self.assertEqual(environment.get('SDKROOT'), sdk)
            self.assertEqual('SDKROOT' in environment, sdk is not None)
            self.assertEqual(environment['RAVA_CLANG'], inherited['RAVA_CLANG'])
            self.assertEqual(environment['CARGO_NET_OFFLINE'], 'true')
            self.assertEqual(environment['CARGO_BUILD_JOBS'], '4')
            self.assertEqual(environment['CARGO_INCREMENTAL'], '0')

    def test_statistics_use_each_sample_and_iteration_count(self):
        rows = [dict(iterations=2, elapsed_ns=value * 2, peak_rss_bytes=1) for value in [5, 1, 9, 4, 6]]
        self.assertEqual(b.summarize(rows), dict(median_ns=5, min_ns=1, max_ns=9, mad_ns=1))
        for rows in [[], [dict(iterations=0, elapsed_ns=1, peak_rss_bytes=1)],
                     [dict(iterations=1, elapsed_ns=1, peak_rss_bytes=0)]]:
            with self.assertRaises(ValueError): b.summarize(rows)

    def test_environment_drops_credentials_and_runtime_overrides(self):
        with patch.dict(os.environ, {'SECRET_TOKEN': 'hidden', 'RAVA_MAX_VALUES': '1'}):
            env = b.clean_env()
        self.assertNotIn('SECRET_TOKEN', env)
        self.assertNotIn('RAVA_MAX_VALUES', env)
        self.assertEqual(env['CARGO_NET_OFFLINE'], 'true')

    def test_process_observes_exact_output_memory_and_space_paths(self):
        with tempfile.TemporaryDirectory(prefix='rava bench ') as directory:
            root = Path(directory)
            record, stdout, stderr = b.run_process([sys.executable, '-c', 'print(42)'], root, b.clean_env(), root / 'logs with spaces')
            b.require_output(stdout, '42\n')
            self.assertEqual(stderr, b'')
            self.assertGreater(record['peak_rss_bytes'], 0)
            self.assertEqual(json.loads((root/'logs with spaces/process.json').read_text())['status'], 'passed')
            with self.assertRaises(ValueError): b.require_output(stdout, '43\n')

    def test_process_retains_exact_non_utf8_argument_bytes_in_valid_json(self):
        raw = b'bad-\xff-argument'
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            record, stdout, stderr = b.run_process(
                [sys.executable, '-c', 'import os,sys; print(os.fsencode(sys.argv[1]).hex())', os.fsdecode(raw)],
                root, b.clean_env(), root / 'logs')
            self.assertEqual(stdout, raw.hex().encode() + b'\n')
            self.assertEqual(stderr, b'')
            retained = (root / 'logs/process.json').read_bytes()
            retained.decode('utf-8')
            decoded = json.loads(retained)
            self.assertEqual(os.fsencode(decoded['command'][-1]), raw)
            self.assertEqual(decoded, record)

    def test_failures_are_retained(self):
        cases = [('exit', 'import sys; print("kept", flush=True); sys.exit(7)', 2, 1024),
                 ('timeout', 'import time; print("kept", flush=True); time.sleep(5)', .05, 1024),
                 ('overflow', 'print("x"*20000)', 2, 64)]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name, code, timeout, limit in cases:
                with self.subTest(name=name), self.assertRaises(b.ProcessFailure):
                    b.run_process([sys.executable, '-c', code], root, b.clean_env(), root/name, timeout, limit)
                result = json.loads((root/name/'process.json').read_text())
                self.assertEqual(result['status'], 'failed')
                self.assertLessEqual(sum((root/name/f'{stream}.log').stat().st_size for stream in ['stdout', 'stderr']), limit)
            self.assertIn('kept', (root/'exit/stdout.log').read_text())
            self.assertIn('timeout', json.loads((root/'timeout/process.json').read_text())['error'])

    def test_missing_program_and_existing_logs_preserve_data(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with self.assertRaises(b.ProcessFailure):
                b.run_process([root/'missing'], root, b.clean_env(), root/'logs')
            original = (root/'logs/process.json').read_bytes()
            with self.assertRaises(FileExistsError):
                b.run_process([sys.executable, '-c', 'pass'], root, b.clean_env(), root/'logs')
            self.assertEqual((root/'logs/process.json').read_bytes(), original)

    def test_log_io_failures_settle_the_process_and_refuse_success(self):
        original_open = Path.open
        for phase in ('open', 'write', 'flush'):
            with self.subTest(phase=phase), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                class FailingLog:
                    def __init__(self, stream): self.stream = stream
                    def __enter__(self): return self
                    def __exit__(self, *args): self.stream.close()
                    def write(self, data):
                        if phase == 'write': raise OSError(errno.ENOSPC, 'No space left on device')
                        return self.stream.write(data)
                    def flush(self):
                        if phase == 'flush': raise OSError(errno.ENOSPC, 'No space left on device')
                        self.stream.flush()
                def opening(path, *args, **kwargs):
                    if path.name == 'stdout.log':
                        if phase == 'open': raise OSError(errno.ENOSPC, 'No space left on device')
                        return FailingLog(original_open(path, *args, **kwargs))
                    return original_open(path, *args, **kwargs)
                command = [sys.executable, '-c',
                           'import time; print("retained output", flush=True); time.sleep(30)']
                with patch.object(Path, 'open', opening), self.assertRaises(b.ProcessFailure) as caught:
                    b.run_process(command, root, b.clean_env(), root/'logs', timeout=5)
                self.assertIn('process log I/O failed', caught.exception.record['error'])
                self.assertNotEqual(caught.exception.record['exit_code'], 0)
                self.assertEqual(json.loads((root/'logs/process.json').read_text())['status'], 'failed')

    def test_result_retention_failure_refuses_success(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with patch.object(measurement, 'save', side_effect=OSError(errno.ENOSPC, 'No space left on device')), \
                    self.assertRaises(b.ProcessFailure) as caught:
                b.run_process([sys.executable, '-c', 'pass'], root, b.clean_env(), root/'logs')
            self.assertEqual(caught.exception.record['status'], 'failed')
            self.assertIn('No space left', caught.exception.record['retention_error'])
            self.assertFalse((root/'logs/process.json').exists())

    def test_manifest_detects_changed_or_missing_inputs(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory); source = root/'source.rava'; source.write_text('original')
            manifest = root/'manifest.json'
            manifest.write_text(json.dumps({'commit': 'test', 'files': {'source.rava': b.sha(source)}}))
            before = b.source_identity(root, manifest)
            self.assertTrue(before['clean'])
            source.write_text('changed')
            with self.assertRaises(ValueError): b.source_identity(root, manifest)
            source.unlink()
            with self.assertRaises(OSError): b.source_identity(root, manifest)

    def test_failed_setup_publishes_report_and_rejects_existing_output(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with patch.object(b, 'run_process') as execute:
                result = b.main(['--workspace', str(root), '--output', str(root/'out')])
                execute.assert_not_called()
            self.assertEqual(result, 1)
            self.assertEqual(json.loads((root/'out/report.json').read_text())['status'], 'failed')
            with self.assertRaises(FileExistsError):
                b.main(['--workspace', str(root), '--output', str(root/'out')])

    def test_source_identity_rejects_parent_repository_and_missing_cargo_manifest(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            subprocess.run(['git', 'init', '-q', str(root)], check=True)
            (root / 'Cargo.toml').write_text('[workspace]\nmembers = []\n')
            (root / '.gitignore').write_text('nested/\n')
            subprocess.run(['git', '-C', str(root), 'add', 'Cargo.toml', '.gitignore'], check=True)
            subprocess.run(['git', '-C', str(root), '-c', 'user.name=Fixture',
                            '-c', 'user.email=fixture@example.invalid', '-c', 'commit.gpgsign=false',
                            'commit', '-qm', 'Create qualification fixture'], check=True)
            nested = root / 'nested'
            nested.mkdir()
            self.assertTrue(b.source_identity(root)['clean'])
            with self.assertRaisesRegex(ValueError, 'repository root'):
                b.source_identity(nested)
            (nested / 'Cargo.toml').write_text('[workspace]\nmembers = []\n')
            with self.assertRaisesRegex(ValueError, 'repository root'):
                b.source_identity(nested)
            (root / 'Cargo.toml').unlink()
            with self.assertRaisesRegex(ValueError, 'contain Cargo.toml'):
                b.source_identity(root)

    def test_storage_accounting_excludes_owned_temporary_binaries(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory); (root/'binaries').mkdir()
            (root/'binaries/app').write_bytes(b'0'*100)
            (root/'report.json').write_bytes(b'1234')
            self.assertEqual(b.retained_size(root), 4)


if __name__ == '__main__': unittest.main()
