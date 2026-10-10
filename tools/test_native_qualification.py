"""Self-tests for the native qualification runner; standard library only."""
import ast
from contextlib import redirect_stderr, redirect_stdout
import io
import json
import operator
import os
from pathlib import Path
import random
import sys
import tempfile
import time
import unittest

from native_qualification import (
    ProcessResult, Qualification, SEED, arithmetic, curated_cases, main, program, run_command,
)


def evaluate_integer(node):
    if isinstance(node, ast.Expression):
        return evaluate_integer(node.body)
    if isinstance(node, ast.Constant) and isinstance(node.value, int):
        return node.value
    if isinstance(node, ast.UnaryOp):
        value = evaluate_integer(node.operand)
        return -value if isinstance(node.op, ast.USub) else value
    if isinstance(node, ast.BinOp):
        operation = {ast.Add: operator.add, ast.Sub: operator.sub, ast.Mult: operator.mul}[type(node.op)]
        return operation(evaluate_integer(node.left), evaluate_integer(node.right))
    raise AssertionError(f"unexpected generated node {node!r}")


class ProcessTests(unittest.TestCase):
    def test_diagnostic_classification_requires_a_failed_structured_report(self):
        def check(text, status=1, stdout=''):
            return Qualification.diagnostic_problem(ProcessResult(['check'], status, stdout, text, 0), 'E_TYPE')
        good = json.dumps({'success': False, 'diagnostics': [{'code': 'E_TYPE', 'message': 'Human wording may change.'}]})
        self.assertEqual(check(good), '')
        for text in ['E_TYPE: old text', '[]', 'null', '{}',
                     json.dumps({'success': True, 'diagnostics': [{'code': 'E_TYPE'}]}),
                     json.dumps({'success': False, 'diagnostics': [{'code': 'E_TYPE_EXTRA'}]}),
                     json.dumps({'success': False, 'diagnostics': []})]:
            self.assertTrue(check(text), text)
        self.assertTrue(check(good, status=0))
        self.assertTrue(check(good, stdout='unexpected'))

    def test_stdout_stderr_status(self):
        result = run_command([sys.executable, "-c", "import sys; print('héllo'); print('note',file=sys.stderr); sys.exit(7)"])
        self.assertTrue(result.completed)
        self.assertEqual(result.returncode, 7)
        self.assertEqual(result.stdout, "héllo\n")
        self.assertEqual(result.stderr, "note\n")
        self.assertGreaterEqual(result.duration_seconds, 0)

    def test_invalid_utf8_is_distinct_from_replacement_character(self):
        bad = run_command([sys.executable, "-c", "import os; os.write(1, bytes([255]))"])
        valid = run_command([sys.executable, "-c", "import os; os.write(1, bytes([239, 191, 189]))"])
        self.assertEqual(bad.stdout, valid.stdout)
        self.assertFalse(bad.output_utf8_valid)
        self.assertFalse(bad.completed)
        self.assertTrue(valid.output_utf8_valid)
        self.assertTrue(valid.completed)
        self.assertIn("UTF-8", Qualification.process_problem(bad))

    def test_missing_program(self):
        with tempfile.TemporaryDirectory() as directory:
            result = run_command([Path(directory)/"absent"])
        self.assertFalse(result.completed)
        self.assertIsNotNone(result.launch_error)
        self.assertIsNone(result.returncode)

    def test_timeout(self):
        result = run_command([sys.executable, "-c", "import time; time.sleep(30)"], timeout=0.05)
        self.assertTrue(result.timed_out)
        self.assertFalse(result.completed)
        self.assertLess(result.duration_seconds, 5)

    @unittest.skipUnless(os.name == "posix", "process-group test requires POSIX")
    def test_timeout_terminates_descendants(self):
        with tempfile.TemporaryDirectory() as directory:
            marker = Path(directory)/"child completed"
            child = f"import time; from pathlib import Path; time.sleep(0.7); Path({str(marker)!r}).write_text('alive')"
            parent = f"import subprocess, sys, time; subprocess.Popen([sys.executable, '-c', {child!r}]); time.sleep(30)"
            result = run_command([sys.executable, "-c", parent], timeout=0.1)
            self.assertTrue(result.timed_out)
            time.sleep(0.8)
            self.assertFalse(marker.exists())

    def test_output_budget(self):
        result = run_command([sys.executable, "-c", "import os, time; os.write(1, b'x'*2000000); time.sleep(20)"],
                             max_capture=1024, timeout=5)
        self.assertTrue(result.output_limited)
        self.assertFalse(result.completed)
        self.assertLessEqual(len(result.stdout), 1024)
        self.assertLess(result.duration_seconds, 5)

    def test_invalid_limits(self):
        for kwargs in [{"timeout": 0}, {"timeout": -1}, {"max_capture": 0}]:
            with self.assertRaises(ValueError):
                run_command([sys.executable], **kwargs)

    def test_paths_are_individual_arguments(self):
        argument = "spaces ; $ ( ) quotation ' \" and newline\n"
        result = run_command([sys.executable, "-c", "import sys; print(repr(sys.argv[1]))", argument])
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stdout, repr(argument)+"\n")


class SourceTests(unittest.TestCase):
    def test_cases_have_unique_names_and_valid_rule_ids(self):
        cases = curated_cases()
        self.assertEqual(len(cases), len({case.name for case in cases}))
        for case in cases:
            self.assertIsInstance(case.source, bytes)
            self.assertIn(case.profile, ("scalar", "m01"))
            self.assertFalse(case.output is not None and case.diagnostic is not None)
            for rule in case.rules:
                self.assertRegex(rule, r"^R\d{3}$")

    def test_generated_values_against_separate_ast_evaluator(self):
        rng = random.Random(SEED)
        for _ in range(1024):
            source, expected = arithmetic(rng)
            python_source = source.replace(" plus ", " + ").replace(" minus ", " - ").replace(" times ", " * ")
            self.assertEqual(evaluate_integer(ast.parse(python_source, mode="eval")), expected)

    def test_generation_is_repeatable(self):
        left, right = random.Random(SEED), random.Random(SEED)
        self.assertEqual([arithmetic(left) for _ in range(100)], [arithmetic(right) for _ in range(100)])

    def test_program_line_endings(self):
        self.assertEqual(program("42"), "def main() ret Int =\n  return 42\n")
        self.assertEqual(program("true", "Bool", "\r\n"), "def main() ret Bool =\r\n  return true\r\n")


class GrammarFixtureTests(unittest.TestCase):
    def test_positive_native_fixtures_follow_canonical_grammar(self):
        root = Path(__file__).resolve().parent.parent
        sys.path.insert(0, str(root / "docs/spec/v0.1/tools"))
        import check_spec
        parser = check_spec.create_parser()
        for case in curated_cases():
            if case.output is not None:
                with self.subTest(case=case.name):
                    check_spec.parse_source(parser, case.source.decode("utf-8"))


class SyntaxRejectionFixtureTests(unittest.TestCase):
    def test_syntax_rejection_fixtures_match_reference(self):
        root = Path(__file__).resolve().parent.parent
        sys.path.insert(0, str(root / "docs/spec/v0.1/tools"))
        import check_spec
        parser = check_spec.create_parser()
        for case in curated_cases():
            if case.diagnostic == "E_PARSE":
                with self.subTest(case=case.name):
                    with self.assertRaises((check_spec.gp.UnexpectedInput, check_spec.gp.DedentError, check_spec.LexicalError)):
                        check_spec.parse_source(parser, case.source.decode("utf-8"))


class ReportTests(unittest.TestCase):
    def qualifier(self, root):
        compiler = root/"compiler"
        runtime = root/"runtime"
        compiler.write_bytes(b"compiler")
        runtime.write_bytes(b"runtime")
        return Qualification(compiler, runtime, root/"report.json", profile="scalar", timeout=2,
                             seed=SEED, generated=0, malformed=0)

    def test_failure_is_saved_and_fails_report(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            q = self.qualifier(root)
            with redirect_stdout(io.StringIO()):
                q.record("failing source", False, category="test", source=b"\xffbroken", problem="fixture")
            report = q.write_report()
            self.assertFalse(report["success"])
            self.assertEqual(report["counts"], {"passed": 0, "failed": 1, "skipped": 0})
            failure = Path(report["results"][0]["failure_source"])
            self.assertEqual(failure.read_bytes(), b"\xffbroken")
            self.assertEqual(json.loads(q.report.read_text())["counts"]["failed"], 1)

    def test_generated_families_are_reported_separately(self):
        with tempfile.TemporaryDirectory() as directory:
            q = self.qualifier(Path(directory))
            q.profile = "m02-values"
            q.generated = 128
            q.record("string", True, category="source")
            report = q.write_report()
            self.assertEqual(report["generated_source_cases"], 128)
            self.assertEqual(report["generated_string_cases"], 128)
            self.assertEqual(report["generated_arithmetic_cases"], 0)

    def test_empty_report_is_incomplete(self):
        with tempfile.TemporaryDirectory() as directory:
            q = self.qualifier(Path(directory))
            self.assertFalse(q.write_report()["success"])

    def test_skips_are_counted_separately(self):
        with tempfile.TemporaryDirectory() as directory:
            q = self.qualifier(Path(directory))
            q.record("a", True, category="test")
            q.record("b", False, category="test", skipped=True, problem="later profile")
            report = q.write_report()
            self.assertTrue(report["success"])
            self.assertEqual(report["counts"], {"passed": 1, "failed": 0, "skipped": 1})

    def test_process_problem_distinguishes_failure_modes(self):
        clean = ProcessResult([], 0, "", "", 0)
        self.assertEqual(Qualification.process_problem(clean), "")
        self.assertIn("exit", Qualification.process_problem(ProcessResult([], 1, "", "", 0)))
        self.assertIn("timeout", Qualification.process_problem(ProcessResult([], -9, "", "", 0, timed_out=True)))
        self.assertIn("output", Qualification.process_problem(ProcessResult([], -9, "", "", 0, output_limited=True)))
        self.assertIn("launch", Qualification.process_problem(ProcessResult([], None, "", "", 0, launch_error="gone")))

    def test_missing_compiler_returns_infrastructure_status(self):
        with tempfile.TemporaryDirectory() as directory, redirect_stderr(io.StringIO()):
            root = Path(directory)
            status = main(["--compiler", str(root/"missing"), "--runtime", str(root/"runtime"), "--report", str(root/"result.json")])
            self.assertEqual(status, 2)
            self.assertFalse((root/"result.json").exists())


if __name__ == "__main__":
    unittest.main()
