"""Real owned-process regressions from the M07 review, with bounded cleanup."""
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest
import warnings
from concurrent.futures import ThreadPoolExecutor
from unittest.mock import patch
import m06_campaign as campaign


def running(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    if sys.platform.startswith('linux'):
        status = Path('/proc') / str(pid) / 'stat'
        try:
            state = status.read_text()
        except (FileNotFoundError, ProcessLookupError):
            # Exit can remove the proc entry after kill(pid, 0) succeeds.
            return False
        return state.split(') ', 1)[1][0] != 'Z'
    return True


class SettlementTests(unittest.TestCase):
    def test_linux_observer_accepts_exit_between_liveness_probe_and_proc_read(self):
        with patch.object(sys, 'platform', 'linux'), patch.object(os, 'kill'):
            for error in (FileNotFoundError(), ProcessLookupError()):
                with self.subTest(error=type(error).__name__), patch.object(Path, 'read_text', side_effect=error):
                    self.assertFalse(running(12345))
            with patch.object(Path, 'read_text', side_effect=PermissionError('unreadable proc')):
                with self.assertRaises(PermissionError):
                    running(12345)

    def test_thousand_pre_cancelled_stages_are_reaped_without_warnings(self):
        with tempfile.TemporaryDirectory() as directory, warnings.catch_warnings(record=True) as seen:
            warnings.simplefilter('always')
            root = Path(directory)
            for i in range(1000):
                scope = campaign.ProcessScope()
                scope.cancel()
                code, interrupted = campaign.execute_process(
                    [sys.executable, '-c', 'import time; time.sleep(60)'],
                    root / str(i), root, os.environ, 5, scope)
                self.assertNotEqual(code, 0)
                self.assertTrue(interrupted)
                self.assertFalse(scope.children)
            self.assertFalse(seen, [str(w.message) for w in seen])

    def test_registration_failure_still_reaps(self):
        real_popen = subprocess.Popen
        children = []
        def spawn(*args, **kwargs):
            process = real_popen(*args, **kwargs)
            children.append(process)
            return process
        scope = campaign.ProcessScope()
        def fail(process):
            scope.children[process.pid] = process
            raise RuntimeError('registration failed')
        with tempfile.TemporaryDirectory() as directory, patch.object(campaign.subprocess, 'Popen', side_effect=spawn), patch.object(scope, 'add', side_effect=fail):
            root = Path(directory)
            with self.assertRaisesRegex(RuntimeError, 'registration failed'):
                campaign.execute_process([sys.executable, '-c', 'import time; time.sleep(60)'], root / 'log', root, os.environ, 5, scope)
        self.assertFalse(scope.children)
        self.assertIsNotNone(children[0].returncode)

    def test_genuine_group_permission_failure_reaps_direct_child_before_reporting(self):
        real_popen = subprocess.Popen
        children = []
        def spawn(*args, **kwargs):
            process = real_popen(*args, **kwargs)
            children.append(process)
            return process
        scope = campaign.ProcessScope()
        scope.cancel()
        with tempfile.TemporaryDirectory() as directory, patch.object(campaign.subprocess, 'Popen', side_effect=spawn), patch.object(campaign.os, 'killpg', side_effect=PermissionError('injected denial')):
            root = Path(directory)
            with self.assertRaisesRegex(PermissionError, 'injected denial'):
                campaign.execute_process([sys.executable, '-c', 'import time; time.sleep(60)'], root / 'log', root, os.environ, 5, scope)
        self.assertFalse(scope.children)
        self.assertIsNotNone(children[0].returncode)

    def test_term_ignoring_descendant_and_concurrent_cancel(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            ready = root / 'ready'
            child = f"import os,signal,time;from pathlib import Path;signal.signal(signal.SIGTERM,signal.SIG_IGN);ready=Path({str(ready)!r});pending=ready.with_suffix('.pending');pending.write_text(str(os.getpid()));pending.replace(ready);time.sleep(60)"
            parent = f"import subprocess,sys,time;subprocess.Popen([sys.executable,'-c',{child!r}]);time.sleep(60)"
            scope = campaign.ProcessScope()
            descendant = None
            try:
                with ThreadPoolExecutor(max_workers=5) as pool:
                    # Startup belongs to fixture preparation. Begin the bounded
                    # cancellation assertion only after the child installs its
                    # TERM handler and publishes a complete readiness record.
                    task = pool.submit(campaign.execute_process, [sys.executable, '-c', parent], root / 'log', root, os.environ, 60, scope)
                    deadline = time.monotonic() + 30
                    while not ready.exists() and not task.done() and time.monotonic() < deadline:
                        time.sleep(0.005)
                    if not ready.exists():
                        scope.cancel()
                        task.result(timeout=6)
                        self.fail(f"descendant startup did not complete: {(root / 'log').read_text()}")
                    descendant = int(ready.read_text())
                    cancels = [pool.submit(scope.cancel) for _ in range(4)]
                    for cancel in cancels:
                        cancel.result()
                    code, interrupted = task.result(timeout=6)
                self.assertNotEqual(code, 0)
                self.assertTrue(interrupted)
                self.assertFalse(scope.children)
                deadline = time.monotonic() + 3
                while running(descendant) and time.monotonic() < deadline:
                    time.sleep(0.01)
                self.assertFalse(running(descendant))
            finally:
                scope.cancel()
                if descendant is not None and running(descendant):
                    os.kill(descendant, signal.SIGKILL)


if __name__ == '__main__':
    unittest.main()
