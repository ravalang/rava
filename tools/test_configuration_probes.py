"""Small subprocess fixtures for native capture ownership and evidence bounds."""
import os
from pathlib import Path
import sys
import shlex
import tempfile
import unittest
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.probe import Probes


class NativeProbeTests(unittest.TestCase):
    def test_arguments_cwd_environment_and_both_streams_are_retained(self):
        probes = Probes()
        result = probes.run([sys.executable, "-c", "import os,sys;print(os.getcwd());print(os.environ['ONLY']);print('error',file=sys.stderr)"], {"ONLY":"selected"})
        self.assertEqual(result.require_success().stdout, b"/\nselected\n")
        self.assertEqual(result.stderr, b"error\n")
        self.assertEqual(result.environment, (("ONLY", "selected"),))
        self.assertEqual(result.cwd, "/")
        self.assertEqual(probes.evidence_bytes, len(result.stdout + result.stderr))

    def test_limit_retains_prefix_and_settles_owned_child(self):
        probes = Probes()
        result = probes.run([sys.executable, "-c", "import os,time;os.write(1,b'x'*8192);time.sleep(10)"], {}, maximum=1024)
        self.assertEqual(result.failure, "output limit")
        self.assertEqual(result.stdout, b"x" * 1024)
        self.assertLess(result.elapsed_ms, 5000)
        with self.assertRaises(CaptureError):
            result.require_success()

    def test_timeout_settles_descendant_and_retains_failed_probe(self):
        with tempfile.TemporaryDirectory() as directory:
            marker = Path(directory) / "survived"
            script = "(/bin/sleep 2; printf survived > %s) & printf started; /bin/sleep 10" % shlex.quote(str(marker))
            result = Probes().run(["/bin/sh", "-c", script], {}, timeout=1.0)
            self.assertEqual(result.failure, "timeout")
            self.assertIn(b"started", result.stdout)
            # A second bounded probe gives any surviving descendant its deadline.
            Probes().run(["/bin/sleep", "2.1"], {})
            self.assertFalse(marker.exists())

    def test_admission_precedes_process_and_failures_release_reservations(self):
        probes = Probes(Budget(Limits(evidence=1)))
        with self.assertRaisesRegex(CaptureError, "evidence"):
            probes.run([sys.executable, "-c", "pass"], {}, maximum=2)
        self.assertEqual(probes.budget.retained, 0)
        probes = Probes()
        with self.assertRaises(FileNotFoundError):
            probes.run(["/does-not-exist-rava-native-probe"], {})
        self.assertEqual(probes.budget.retained, 0)
        self.assertEqual(probes.results, [])
        with self.assertRaisesRegex(CaptureError, "explicitly selected"):
            probes.run(["python", "-c", "pass"], {})

    def test_repeated_outputs_stay_admitted_after_scratch_release(self):
        args = ["/bin/echo", "retained"]
        probes = Probes()
        probes.run(args, {}, maximum=16).require_success()
        once = probes.budget.retained
        probes.run(args, {}, maximum=16).require_success()
        self.assertEqual(probes.budget.retained, 2 * once)
        self.assertEqual(probes.evidence_bytes, 18)
        peak = probes.budget.peak
        exact = Probes(Budget(Limits(metadata=peak)))
        exact.run(args, {}, maximum=16).require_success()
        exact.run(args, {}, maximum=16).require_success()
        short = Probes(Budget(Limits(metadata=peak-1)))
        short.run(args, {}, maximum=16).require_success()
        retained = short.budget.retained
        with self.assertRaisesRegex(CaptureError, "metadata"):
            short.run(args, {}, maximum=16)
        self.assertEqual(short.budget.retained, retained)
        self.assertEqual(len(short.results), 1)

    def test_metadata_peak_and_evidence_cumulative_boundaries(self):
        args = [sys.executable, "-c", "print('x')"]
        probes = Probes()
        probes.run(args, {}, maximum=8).require_success()
        peak = probes.budget.peak
        Probes(Budget(Limits(metadata=peak))).run(args, {}, maximum=8).require_success()
        limited = Probes(Budget(Limits(metadata=peak-1)))
        with self.assertRaisesRegex(CaptureError, "metadata"):
            limited.run(args, {}, maximum=8)
        self.assertEqual(limited.budget.retained, 0)
        probes = Probes(Budget(Limits(evidence=10)))
        probes.run(args, {}, maximum=8)
        probes.run(args, {}, maximum=8)
        with self.assertRaisesRegex(CaptureError, "evidence"):
            probes.run(args, {}, maximum=8)


if __name__ == "__main__":
    unittest.main()
