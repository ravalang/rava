"""Captured provider composition; process ownership is exercised by probe tests."""
from pathlib import Path
import tempfile
import unittest
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.inventory import Root
from configuration_host.normalizer import TapiNormalizer
from configuration_host.probe import Probes, Result


class ObservedProbes(Probes):
    def __init__(self, budget, observer=lambda: None, output=b"normalized", error=b"", code=0):
        super().__init__(budget)
        self.observer, self.output, self.error, self.code = observer, output, error, code

    def _execute(self, argv, environment, timeout, maximum):
        self.observer()
        return Result(argv, environment, "/", self.code, None, 0, self.output, self.error)


class TapiNormalizerTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.base = Path(self.temp.name)
        (self.base / "tool").mkdir()
        (self.base / "sdk").mkdir()
        (self.base / "deps").mkdir()
        (self.base / "tool/tapi").write_bytes(b"captured tool")
        (self.base / "tool/tapi").chmod(0o755)
        (self.base / "sdk/one.tbd").write_bytes(b"captured input")
        (self.base / "deps/library").write_bytes(b"captured dependency")

    def tearDown(self):
        self.temp.cleanup()

    def run_provider(self, limits=None, observer=lambda: None, output=b"normalized", error=b"", code=0):
        budget = Budget(limits)
        with Root(self.base / "tool", budget) as tool, Root(self.base / "sdk", budget) as sdk, Root(self.base / "deps", budget) as deps:
            tool.capture_file("tapi")
            sdk.capture_file("one.tbd")
            deps.capture_file("library")
            probes = ObservedProbes(budget, observer, output, error, code)
            normalize = TapiNormalizer(tool, "tapi", (deps,), sdk, probes)
            return normalize("one.tbd"), probes, budget

    def test_exact_captured_invocation_and_retained_output(self):
        output, probes, budget = self.run_provider()
        self.assertEqual(output, b"normalized")
        self.assertEqual(probes.results[0].arguments, (
            str((self.base / "tool/tapi").resolve()), "archive", "--merge",
            str((self.base / "sdk/one.tbd").resolve()), "-o", "-"))
        self.assertEqual(probes.results[0].environment, ())
        self.assertEqual(probes.results[0].cwd, "/")
        self.assertEqual(probes.evidence_bytes, len(output))
        self.assertLess(budget.retained, budget.peak)

    def test_executable_and_input_require_prior_capture_and_one_ledger(self):
        budget = Budget()
        with Root(self.base / "tool", budget) as tool, Root(self.base / "sdk", budget) as sdk:
            probes = ObservedProbes(budget)
            with self.assertRaisesRegex(CaptureError, "captured executable"):
                TapiNormalizer(tool, "tapi", (), sdk, probes)
            tool.capture_file("tapi")
            normalize = TapiNormalizer(tool, "tapi", (), sdk, probes)
            with self.assertRaisesRegex(CaptureError, "already captured"):
                normalize("one.tbd")
            with self.assertRaisesRegex(CaptureError, "one shared"):
                TapiNormalizer(tool, "tapi", (), sdk, ObservedProbes(Budget()))
            self.assertEqual(probes.results, [])

    def test_same_bytes_replacement_of_tool_input_or_dependency_rejects(self):
        for location in ("tool/tapi", "sdk/one.tbd", "deps/library"):
            def replace():
                original = self.base / location
                replacement = self.base / "replacement"
                replacement.write_bytes(original.read_bytes())
                replacement.chmod(original.stat().st_mode)
                replacement.replace(original)
            with self.subTest(location=location), self.assertRaisesRegex(CaptureError, "revision changed"):
                self.run_provider(observer=replace)

    def test_diagnostic_output_and_failed_outcomes_retain_evidence(self):
        budget = Budget()
        with Root(self.base / "tool", budget) as tool, Root(self.base / "sdk", budget) as sdk:
            tool.capture_file("tapi")
            sdk.capture_file("one.tbd")
            for error, code, message in ((b"warning", 0, "diagnostics"), (b"failure", 1, "probe failed")):
                probes = ObservedProbes(budget, error=error, code=code)
                normalize = TapiNormalizer(tool, "tapi", (), sdk, probes)
                with self.assertRaisesRegex(CaptureError, message):
                    normalize("one.tbd")
                self.assertEqual(len(probes.results), 1)
                self.assertEqual(probes.results[0].stderr, error)

    def test_exact_combined_metadata_allowance(self):
        _, _, budget = self.run_provider()
        self.run_provider(limits=Limits(metadata=budget.peak))
        with self.assertRaisesRegex(CaptureError, "metadata"):
            self.run_provider(limits=Limits(metadata=budget.peak-1))


if __name__ == "__main__":
    unittest.main()
