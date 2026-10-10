#!/usr/bin/env python3
"""Black-box qualification of Rava's native compiler (Python 3.9+).

Example:
    python3 tools/native_qualification.py --compiler target/debug/rava \
        --runtime target/debug/librava_runtime.a --profile m01 \
        --report target/qualification/native.json
"""
from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict, dataclass
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import random
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from typing import Dict, List, Mapping, Optional, Sequence, Tuple, Union

SEED = 20260919
MAX_CAPTURE = 1024 * 1024
PROFILE_RANK = {"scalar": 0, "m01": 1, "m02-numeric": 2, "m02-values": 3, "m02-matching": 4, "m02-repeat": 5}


@dataclass
class ProcessResult:
    command: List[str]
    returncode: Optional[int]
    stdout: str
    stderr: str
    duration_seconds: float
    timed_out: bool = False
    output_limited: bool = False
    launch_error: Optional[str] = None
    output_utf8_valid: bool = True

    @property
    def completed(self) -> bool:
        return not (self.timed_out or self.output_limited or self.launch_error) and self.output_utf8_valid


def run_command(
    command: Sequence[Union[str, Path]], *, cwd: Optional[Path] = None,
    environment: Optional[Mapping[str, str]] = None, timeout: float = 20.0,
    max_capture: int = MAX_CAPTURE,
) -> ProcessResult:
    """Own and bound a subprocess; capture output without an unbounded RAM buffer."""
    if timeout <= 0 or max_capture <= 0:
        raise ValueError("timeout and max_capture must be positive")
    args = [str(argument) for argument in command]
    started = time.monotonic()
    with tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stderr:
        try:
            process = subprocess.Popen(
                args, cwd=str(cwd) if cwd else None,
                env=dict(environment) if environment is not None else None,
                stdout=stdout, stderr=stderr, stdin=subprocess.DEVNULL,
                start_new_session=(os.name == "posix"),
            )
        except OSError as error:
            return ProcessResult(args, None, "", "", time.monotonic() - started,
                                 launch_error=str(error))
        timed_out = False
        output_limited = False
        # Poll files so a runaway diagnostic producer is stopped during execution.
        while process.poll() is None:
            if time.monotonic() - started > timeout:
                timed_out = True
            if os.fstat(stdout.fileno()).st_size + os.fstat(stderr.fileno()).st_size > max_capture:
                output_limited = True
            if timed_out or output_limited:
                try:
                    if os.name == "posix":
                        os.killpg(process.pid, signal.SIGKILL)
                    else:
                        process.kill()
                except ProcessLookupError:
                    pass
                process.wait()
                break
            time.sleep(0.005)
        code = process.wait()
        output_limited = output_limited or (
            os.fstat(stdout.fileno()).st_size + os.fstat(stderr.fileno()).st_size > max_capture
        )
        stdout.seek(0)
        stderr.seek(0)
        out_bytes = stdout.read(max_capture)
        err_bytes = stderr.read(max_capture)
        output_utf8_valid = True
        try:
            out = out_bytes.decode("utf-8", errors="strict")
            err = err_bytes.decode("utf-8", errors="strict")
        except UnicodeDecodeError:
            output_utf8_valid = False
            out = out_bytes.decode("utf-8", errors="replace")
            err = err_bytes.decode("utf-8", errors="replace")
        return ProcessResult(args, code, out, err, time.monotonic() - started,
                             timed_out, output_limited, output_utf8_valid=output_utf8_valid)


@dataclass(frozen=True)
class SourceCase:
    name: str
    source: bytes
    profile: str = "scalar"
    output: Optional[str] = None
    diagnostic: Optional[str] = None
    rules: Tuple[str, ...] = ()


def source_case(name: str, source: str, **kwargs: object) -> SourceCase:
    return SourceCase(name, source.encode("utf-8"), **kwargs)


def program(expression: str, result_type: str = "Int", newline: str = "\n") -> str:
    return f"def main() ret {result_type} ={newline}  return {expression}{newline}"


def arithmetic(rng: random.Random, depth: int = 0) -> Tuple[str, int]:
    """Generate source and its independent Python integer value together."""
    if depth >= 4 or rng.randrange(4) == 0:
        bits = rng.choice([0, 4, 16, 64, 128, 256])
        value = rng.getrandbits(bits)
        spelling = hex(value) if rng.randrange(3) == 0 else str(value)
        if rng.randrange(4) == 0:
            return "(-" + spelling + ")", -value
        return spelling, value
    left, a = arithmetic(rng, depth + 1)
    right, b = arithmetic(rng, depth + 1)
    operator = rng.choice(["+", "-", "*", "plus", "minus", "times"])
    value = a + b if operator in ("+", "plus") else a - b if operator in ("-", "minus") else a * b
    return f"({left} {operator} {right})", value


def curated_cases() -> List[SourceCase]:
    cases: List[SourceCase] = []
    scalars = [
        ("forty_two", "6 times 7", 42),
        ("operator_precedence", "1 + 2 * 3", 7),
        ("parenthesis_precedence", "(1 + 2) times 3", 9),
        ("left_associativity", "20 - 3 - 4", 13),
        ("right_nested_subtraction", "8 minus (3 minus 1)", 6),
        ("two_negative_operands", "-7 * -6", 42),
        ("positive_sign", "+00042", 42),
        ("zero", "0x0", 0),
        ("digit_separators", "999_999 plus 1", 1000000),
        ("hexadecimal", "0xDEAD_BEEF", 0xDEADBEEF),
        ("hexadecimal_groups", "0xFF_FF + 1", 65536),
        ("signed_beyond_64_bits", "-18446744073709551616 minus 1", -(2**64)-1),
        ("beyond_128_bits", "340282366920938463463374607431768211456 + 1", 2**128+1),
        ("large_multiplication", "12345678901234567890 * 98765432109876543210", 12345678901234567890*98765432109876543210),
        ("large_cancellation", "999999999999999999999999 - 999999999999999999999999", 0),
        ("negative_zero", "-0", 0),
        ("mixed_word_symbol_operators", "6 times (4 + 3) minus 2 * 5", 32),
        ("thousand_digit_integer", "9" * 1000 + " + 1", 10**1000),
    ]
    for name, expression, value in scalars:
        cases.append(source_case(name, program(expression), output=str(value)+"\n", rules=("R009", "R010")))
    for name, expression, result_type, output in [
        ("bool_true", "true", "Bool", "true\n"),
        ("bool_false", "false", "Bool", "false\n"),
        ("unit_result", "()", "Unit", ""),
    ]:
        cases.append(source_case(name, program(expression, result_type), output=output, rules=("R012", "R021")))
    cases.extend([
        source_case("locals", "def main() ret Int =\n  let amount be 6\n  let b as Int be 7\n  return amount times b\n", output="42\n", rules=("R015", "R017")),
        source_case("bool_local", "def main() ret Bool =\n  let amount as Bool be false\n  return amount\n", output="false\n", rules=("R015",)),
        source_case("crlf_unicode_comment", "# ação 🙂\r\ndef main() ret Int =\r\n  # cálculo\r\n  return 42\r\n", output="42\n", rules=("R007",)),
        source_case("bare_cr_line_endings", program("42", newline="\r"), output="42\n", rules=("R007",)),
        source_case("no_final_newline", program("42").rstrip("\n"), output="42\n", rules=("R007",)),
        source_case("blank_lines_comments", "\n# heading\n\ndef main() ret Int =\n\n  # inside\n  let x be 6\n\n  return x * 7 # end\n\n", output="42\n", rules=("R007",)),
        source_case("multiline_parentheses", "def main() ret Int =\n  return (6 +\n    1) * 6\n", output="42\n", rules=("R008",)),
        source_case("empty_library", "", rules=("R007",)),
        source_case("comment_library", "# pure library\n", rules=("R007",)),
    ])
    negatives = [
        ("return_type", program("true"), "E_TYPE", "R015"),
        ("bool_return_type", program("1", "Bool"), "E_TYPE", "R015"),
        ("unit_return_type", program("()"), "E_TYPE", "R015"),
        ("arithmetic_type", program("1 plus true"), "E_TYPE", "R010"),
        ("unary_type", program("-true"), "E_TYPE", "R010"),
        ("annotation_type", "def main() ret Int =\n  let amount as Bool be 6\n  return 42\n", "E_TYPE", "R015"),
        ("missing_return", "def main() ret Int =\n  let amount be 1\n", "E_MISSING_RETURN", "R021"),
        ("unit_missing_return", "def main() ret Unit =\n  let amount be 1\n", "E_MISSING_RETURN", "R021"),
        ("unreachable", "def main() ret Int =\n  return 1\n  return 2\n", "E_UNREACHABLE", "R021"),
        ("unbound_name", program("missing"), "E_SCOPE", "R017"),
        ("absent_subject", program("it"), "E_SUBJECT", "R018"),
        ("duplicate_local", "def main() ret Int =\n  let amount be 1\n  let amount be 2\n  return amount\n", "E_SCOPE", "R017"),
        ("unused_function_type_error", "def helper() ret Int =\n  return false\n"+program("42"), "E_TYPE", "R015"),
        ("duplicate_function", program("1")+program("2"), "E_SCOPE", "R016"),
        ("incomplete_hex", program("0x"), "E_PARSE", "R009"),
        ("invalid_hex", program("0xGG"), "E_PARSE", "R009"),
        ("repeated_separator", program("1__2"), "E_PARSE", "R009"),
        ("trailing_separator", program("1_"), "E_PARSE", "R009"),
        ("whitespace_number", program("1 000"), "E_PARSE", "R009"),
        ("tab_indentation", "def main() ret Int =\n\treturn 42\n", "E_PARSE", "R007"),
        ("tab_comment", "#\t\n"+program("42"), "E_PARSE", "R007"),
        ("tab_between_tokens", "def main() ret Int =\n  return\t42\n", "E_PARSE", "R007"),
        ("incorrect_dedent", "def main() ret Int =\n  let amount be 1\n return amount\n", "E_PARSE", "R007"),
        ("missing_close", program("(1 + 2"), "E_PARSE", "R007"),
        ("extra_close", program("1 + 2)"), "E_PARSE", "R007"),
        ("missing_expression", "def main() ret Int =\n  return\n", "E_PARSE", "R007"),
    ]
    for name, source, diagnostic, rule in negatives:
        cases.append(source_case(name, source, diagnostic=diagnostic, rules=(rule,)))
    m01 = [
        ("simple_labelled_call", "def twice(value of Int) ret Int =\n  return value times 2\n"+program("call twice(value: 21)"), "42\n"),
        ("reordered_labels", "def subtract(left of Int, right of Int) ret Int =\n  return left - right\n"+program("call subtract(right: 8, left: 50)"), "42\n"),
        ("external_internal_label", "def combine amounts(for amount of Int, plus extra of Int) ret Int =\n  return amount + extra\n"+program("call combine amounts(plus: 2, for: 40)"), "42\n"),
        ("unary_subject", "def increment(value of Int) ret Int =\n  return it + 1\n"+program("call increment(value: 41)"), "42\n"),
        ("forward_reference", program("call answer()")+"def answer() ret Int =\n  return 42\n", "42\n"),
        ("multiword_function", "def find answer(for number of Int) ret Int =\n  return number * 7\n"+program("call find answer(for: 6)"), "42\n"),
        ("operator_word_function", "def first or zero(value of Int) ret Int =\n  return value\n"+program("call first or zero(value: 42)"), "42\n"),
        ("nested_calls", "def plus one(value of Int) ret Int =\n  return value + 1\n"+program("call plus one(value: call plus one(value: 40))"), "42\n"),
        ("conditional_true", program("when true then 42 otherwise 0"), "42\n"),
        ("conditional_false", program("when false then 0 otherwise 42"), "42\n"),
        ("nested_conditional", program("when true then (when false then 0 otherwise 42) otherwise 1"), "42\n"),
        ("runtime_condition", "def choose(value of Int) ret Int =\n  return when value >= 10 then 42 otherwise 0\n"+program("call choose(value: 15)"), "42\n"),
        ("boolean_precedence", program("true or false and false", "Bool"), "true\n"),
        ("boolean_not", program("not false", "Bool"), "true\n"),
        ("integer_equality", program("42 is 42", "Bool"), "true\n"),
        ("integer_inequality", program("42 is not 43", "Bool"), "true\n"),
        ("large_comparison", program("18446744073709551616 > 18446744073709551615", "Bool"), "true\n"),
        ("negative_comparison", program("-18446744073709551616 < -1", "Bool"), "true\n"),
        ("boolean_equality", program("true == false", "Bool"), "false\n"),
        ("conditional_binding", "def main() ret Int =\n  let amount be when false then 0 otherwise 40\n  return amount + 2\n", "42\n"),
    ]
    for name, source, output in m01:
        cases.append(source_case(name, source, profile="m01", output=output, rules=("R005", "R016", "R022")))
    m01.extend([
        ("not_over_comparison", program("not 1 < 2", "Bool"), "false\n"),
        ("unit_equality", program("() == ()", "Bool"), "true\n"),
        ("unit_inequality", program("() != ()", "Bool"), "false\n"),
        ("escaped_function_name", "def `first or zero`(value of Int) ret Int =\n  return value\n"+program("call first or zero(value: 42)"), "42\n"),
        ("call_escaped_name", "def first or zero(value of Int) ret Int =\n  return value\n"+program("call `first or zero`(value: 42)"), "42\n"),
        ("trailing_parameter_commas", "def plus two(value of Int,) ret Int =\n  return value + 2\n"+program("call plus two(value: 40,)"), "42\n"),
        ("different_call_arities", "def one() ret Int =\n  return 1\ndef add(first left of Int, second right of Int) ret Int =\n  return left + right\n"+program("call add(first: call one(), second: 41)"), "42\n"),
        ("ordinary_recursion", "def factorial(value of Int) ret Int =\n  return when value <= 1 then 1 otherwise (value * call factorial(value: value - 1))\n"+program("call factorial(value: 30)"), "265252859812191058636308480000000\n"),
        ("tail_accumulator", "def sum down(value of Int, total of Int) ret Int =\n  return when value <= 0 then total otherwise (call sum down(value: value - 1, total: total + value))\n"+program("call sum down(total: 0, value: 100000)"), "5000050000\n"),
        ("mutual_tail_different_arities", "def even(value of Int) ret Bool =\n  return when value <= 0 then true otherwise (call odd(value: value - 1, marker: false))\ndef odd(value of Int, marker of Bool) ret Bool =\n  return when value <= 0 then marker otherwise (call even(value: value - 1))\n"+program("call even(value: 100001)", "Bool"), "false\n"),
        ("short_circuit_and", "def forever() ret Bool =\n  return call forever()\n"+program("false and call forever()", "Bool"), "false\n"),
        ("short_circuit_or", "def forever() ret Bool =\n  return call forever()\n"+program("true or call forever()", "Bool"), "true\n"),
        ("selected_branch_only", "def forever() ret Int =\n  return call forever()\n"+program("when false then (call forever()) otherwise 42"), "42\n"),
    ])
    for name, source, output in m01[20:]:
        cases.append(source_case(name, source, profile="m01", output=output, rules=("R005", "R016", "R019", "R022")))
    for arity in [0, 1, 2, 16, 31, 32]:
        params = ", ".join(f"parameter{i} of Int" for i in range(arity))
        args = ", ".join(f"parameter{i}: {i+1}" for i in reversed(range(arity)))
        expression = "42" if arity == 0 else " + ".join(f"parameter{i}" for i in range(arity))
        source = f"def combine({params}) ret Int =\n  return {expression}\n" + program(f"call combine({args})")
        expected = 42 if arity == 0 else arity*(arity+1)//2
        cases.append(source_case(f"native_arity_{arity:02}", source, profile="m01", output=f"{expected}\n", rules=("R016", "R019")))
    m01_negative = [
        ("local_call_shadow", "def answer() ret Int =\n  return 42\ndef main() ret Int =\n  let answer be 1\n  return call answer()\n", "E_TYPE"),
        ("parameter_call_shadow", "def answer() ret Int =\n  return 42\ndef invoke(answer of Int) ret Int =\n  return call answer()\ndef main() ret Int =\n  return call invoke(answer: 1)\n", "E_TYPE"),
        ("logical_not_under_minus", program("-not true"), "E_PARSE"),
        ("logical_not_under_plus", program("+not false"), "E_PARSE"),
        ("conditional_under_not", program("not when true then true otherwise false", "Bool"), "E_PARSE"),
        ("uppercase_call_label", "def identity(value of Int) ret Int =\n  return value\n"+program("call identity(Value: 42)"), "E_PARSE"),
        ("conditional_needs_parentheses_in_sum", program("1 plus when true then 2 otherwise 3"), "E_PARSE"),
        ("conditional_needs_parentheses_under_sign", program("-when true then 2 otherwise 3"), "E_PARSE"),
        ("conditional_condition_needs_parentheses", program("when when true then false otherwise true then 2 otherwise 3"), "E_PARSE"),
        ("missing_label", "def add(amount of Int, extra of Int) ret Int =\n  return amount + extra\n"+program("call add(amount: 1)"), "E_LABEL"),
        ("duplicate_label", "def add(amount of Int, extra of Int) ret Int =\n  return amount + extra\n"+program("call add(amount: 1, amount: 2)"), "E_LABEL"),
        ("unknown_label", "def add(amount of Int) ret Int =\n  return amount\n"+program("call add(wrong: 1)"), "E_LABEL"),
        ("call_argument_type", "def add(amount of Int) ret Int =\n  return amount\n"+program("call add(amount: true)"), "E_TYPE"),
        ("conditional_type", program("when 1 then 42 otherwise 0"), "E_TYPE"),
        ("conditional_branch_type", program("when true then 42 otherwise false"), "E_TYPE"),
        ("boolean_operator_type", program("1 and true", "Bool"), "E_TYPE"),
        ("comparison_type", program("1 == true", "Bool"), "E_TYPE"),
        ("multiple_parameter_subject", "def add(amount of Int, extra of Int) ret Int =\n  return it\n"+program("42"), "E_SUBJECT"),
    ]
    for name, source, diagnostic in m01_negative:
        cases.append(source_case(name, source, profile="m01", diagnostic=diagnostic, rules=("R015", "R016", "R018", "R022")))
    return cases


class Qualification:
    def __init__(self, compiler: Path, runtime: Path, report: Path, *, profile: str,
                 timeout: float, seed: int, generated: int, malformed: int):
        self.compiler = compiler.resolve()
        self.runtime = runtime.resolve()
        self.report = report.resolve()
        self.profile = profile
        self.timeout = timeout
        self.seed = seed
        self.generated = generated
        self.malformed = malformed
        self.results: List[Dict[str, object]] = []
        self.environment = dict(os.environ)
        self.environment["RAVA_RUNTIME_LIB"] = str(self.runtime)
        self._counter = 0
        self._temporary: Optional[tempfile.TemporaryDirectory] = None
        self.root = Path()
        self.started = time.monotonic()

    def invoke(self, arguments: Sequence[Union[str, Path]], *, environment: Optional[Mapping[str, str]] = None,
               timeout: Optional[float] = None) -> ProcessResult:
        return run_command([self.compiler, *arguments], cwd=self.root,
                           environment=environment or self.environment,
                           timeout=timeout or self.timeout)

    def record(self, name: str, success: bool, *, category: str,
               processes: Sequence[ProcessResult] = (), problem: str = "",
               source: Optional[bytes] = None, skipped: bool = False,
               rules: Sequence[str] = ()) -> None:
        entry: Dict[str, object] = {
            "name": name, "category": category,
            "status": "skipped" if skipped else "passed" if success else "failed",
            "rules": list(rules),
        }
        if source is not None:
            entry["source_sha256"] = hashlib.sha256(source).hexdigest()
        if problem:
            entry["detail"] = problem
        entry["duration_seconds"] = sum(p.duration_seconds for p in processes)
        if not success and not skipped:
            entry["processes"] = [asdict(p) for p in processes]
            if source is not None:
                failure_dir = self.report.parent / (self.report.stem + "-failures")
                failure_dir.mkdir(parents=True, exist_ok=True)
                failure_path = failure_dir / (re.sub(r"[^a-zA-Z0-9_-]", "_", name) + ".rava")
                failure_path.write_bytes(source)
                entry["failure_source"] = str(failure_path)
        self.results.append(entry)
        if entry["status"] == "failed":
            print(f"FAIL {name}: {problem}", flush=True)
        elif len(self.results) % 25 == 0:
            print(f"Completed {len(self.results)} cases", flush=True)

    def new_source(self, source: bytes, name: str = "input.rava") -> Tuple[Path, Path]:
        self._counter += 1
        directory = self.root / f"case {self._counter:05}"
        directory.mkdir()
        path = directory / name
        path.write_bytes(source)
        return path, directory / "native app"

    @staticmethod
    def process_problem(result: ProcessResult, expected_status: int = 0) -> str:
        if result.launch_error:
            return "process launch failed: " + result.launch_error
        if result.timed_out:
            return "subprocess exceeded its timeout"
        if result.output_limited:
            return "subprocess exceeded its output budget"
        if not result.output_utf8_valid:
            return "subprocess produced malformed UTF-8 output"
        if result.returncode != expected_status:
            return f"expected exit {expected_status}, observed {result.returncode}"
        return ""

    @classmethod
    def diagnostic_problem(cls, result: ProcessResult, code: str, status: int = 1) -> str:
        """Check the stable diagnostic protocol, independently of terminal wording."""
        problem = cls.process_problem(result, status)
        if problem:
            return problem
        if result.stdout:
            return "unexpected stdout from a failed check"
        try:
            report = json.loads(result.stderr)
            if report["success"] is not False:
                return "diagnostic report must indicate failure"
            if not any(item["code"] == code for item in report["diagnostics"]):
                return f"expected diagnostic {code}"
        except (ValueError, KeyError, TypeError):
            return "missing structured diagnostic report"
        return ""

    def release_executable(self, path: Optional[Path]) -> None:
        """Release a completed test executable inside this qualifier's root."""
        if path is None:
            return
        path = Path(path)
        root = self.root.resolve()
        if path.is_symlink() or root not in path.resolve().parents:
            raise ValueError("executable cleanup requires an owned regular path")
        if path.resolve() in {self.compiler, self.runtime, self.report}:
            raise ValueError("compiler, runtime and report are retained")
        if path.exists():
            if not path.is_file():
                raise ValueError("executable cleanup requires a regular file")
            path.unlink()

    def source_test(self, case: SourceCase) -> None:
        if PROFILE_RANK[case.profile] > PROFILE_RANK[self.profile]:
            self.record(case.name, False, category="source", source=case.source, skipped=True,
                        problem=f"requires {case.profile} profile", rules=case.rules)
            return
        source, executable = self.new_source(case.source)
        runnable = None
        checked = self.invoke(["check", source, "--json"])
        expected = 1 if case.diagnostic else 0
        problem = self.process_problem(checked, expected)
        if not problem and case.diagnostic:
            problem = self.diagnostic_problem(checked, case.diagnostic)
        processes = [checked]
        if not problem and case.output is not None:
            built = self.invoke(["build", source, "-o", executable])
            processes.append(built)
            problem = self.process_problem(built)
            if not problem:
                if not executable.is_file():
                    problem = "build completed without an executable file"
                else:
                    with executable.open("rb") as binary:
                        header = binary.read(4)
                    if header not in [b"\x7fELF", b"\xcf\xfa\xed\xfe", b"\xfe\xed\xfa\xcf",
                                      b"\xce\xfa\xed\xfe", b"\xfe\xed\xfa\xce",
                                      b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca"]:
                        problem = f"unrecognized native executable header {header!r}"
            if not problem:
                relocated = executable.parent / "relocated"
                relocated.mkdir()
                runnable = relocated / "app"
                executable.rename(runnable)
                env = {k: v for k, v in self.environment.items() if not k.startswith("RAVA_")}
                env["PATH"] = "/usr/bin:/bin"
                ran = run_command([runnable], cwd=relocated, environment=env, timeout=self.timeout)
                processes.append(ran)
                problem = self.process_problem(ran)
                if not problem and ran.stdout != case.output:
                    problem = f"expected stdout {case.output[:160]!r}, observed {ran.stdout[:160]!r}"
                if not problem and ran.stderr:
                    problem = f"unexpected native stderr {ran.stderr[:160]!r}"
        if not problem:
            self.release_executable(runnable)
        self.record(case.name, not problem, category="source", processes=processes,
                    problem=problem, source=case.source, rules=case.rules)

    def malformed_tests(self, templates: Optional[Sequence[bytes]] = None) -> None:
        rng = random.Random(self.seed ^ 0xA071)
        boundaries = [
            b"\xff", b"\xc0\x80", b"\xed\xa0\x80", b"\xf4\x90\x80\x80",
            b"\xef\xbb\xbf", b"\x00", b"\r", b"\r\n", b"#\xff\n", b"def", b"def ",
            b"def main(", b"def main() ret", b"def main() ret Int =", b"def main() ret Int =\n",
            b"def main() ret Int =\n  return", b"([)]", b"}}}}", b"\x1b[2J", b"\xe2\x80\xae",
        ]
        cases = list(boundaries)
        alphabet = b"def main() ret Int Bool Unit =\n\r\t ()[]{}123_+*-:;#`\"true false otherwise "
        templates = list(templates) if templates else [case.source for case in curated_cases() if case.output is not None]
        for i in range(self.malformed):
            size = rng.randrange(0, 1024)
            if i % 2 == 0:
                mutated = bytearray(rng.choice(templates))
                for _ in range(rng.randrange(1, 8)):
                    point = rng.randrange(len(mutated)+1)
                    if rng.randrange(2) and point < len(mutated):
                        del mutated[point:point+rng.randrange(1, 8)]
                    else:
                        mutated[point:point] = bytes([rng.randrange(256)])
                cases.append(bytes(mutated))
            elif i % 3 == 0:
                cases.append(bytes(rng.randrange(256) for _ in range(size)))
            else:
                cases.append(bytes(rng.choice(alphabet) for _ in range(size)))
        for i, data in enumerate(cases):
            source, _ = self.new_source(data)
            result = self.invoke(["check", source], timeout=min(self.timeout, 5.0))
            problem = ""
            if not result.completed:
                problem = self.process_problem(result)
            elif result.returncode not in (0, 1):
                problem = f"source checking returned {result.returncode}; expected success or source diagnostic"
            self.record(f"malformed_{i:04}", not problem, category="malformed", processes=[result],
                        problem=problem, source=data, rules=("R007", "R071"))

    def budget_tests(self) -> None:
        for name, data in [
            ("nested_parenthesis_budget", program("("*4096 + "1" + ")"*4096).encode()),
            ("unary_nesting_budget", program("-"*4096 + "1").encode()),
            ("left_tree_budget", program("1 + "*4096 + "1").encode()),
        ]:
            source, _ = self.new_source(data)
            result = self.invoke(["check", source, "--json"], timeout=min(self.timeout, 5.0))
            problem = self.diagnostic_problem(result, "E_LIMIT")
            self.record(name, not problem, category="budgets", processes=[result], problem=problem,
                        source=data, rules=("R007",))
        oversized = b"#" + b"a"*(16*1024*1024)
        source, _ = self.new_source(oversized)
        result = self.invoke(["check", source], timeout=min(self.timeout, 5.0))
        problem = self.process_problem(result, 1)
        self.record("source_size_budget", not problem, category="budgets", processes=[result], problem=problem)

    def build_boundary_tests(self) -> None:
        data = program("6 times 7").encode()
        source, executable = self.new_source(data, "source ; $ literal.rava")
        direct = self.invoke(["run", source])
        problem = self.process_problem(direct)
        if not problem and direct.stdout != "42\n":
            problem = f"run output {direct.stdout[:120]!r}"
        self.record("cli_run_path_punctuation", not problem, category="build", processes=[direct], problem=problem)

        protected = b"existing content\x00\xff"
        for name, mode in [("existing_output", "file"), ("output_symlink", "symlink"), ("output_directory", "directory")]:
            source, executable = self.new_source(data)
            sentinel = executable.parent / "preserved"
            sentinel.write_bytes(protected)
            if mode == "file":
                executable.write_bytes(protected)
            elif mode == "symlink":
                executable.symlink_to(sentinel)
            else:
                executable.mkdir()
                (executable/"keep").write_bytes(protected)
            result = self.invoke(["build", source, "-o", executable])
            problem = self.process_problem(result, 2)
            if sentinel.read_bytes() != protected:
                problem = "existing target changed"
            if mode == "file" and executable.read_bytes() != protected:
                problem = "existing output changed"
            if mode == "symlink" and not executable.is_symlink():
                problem = "output symlink replaced"
            if mode == "directory" and (executable/"keep").read_bytes() != protected:
                problem = "output directory changed"
            self.record(name, not problem, category="build", processes=[result], problem=problem)

        source, _ = self.new_source(data)
        result = self.invoke(["build", source, "-o", source])
        problem = self.process_problem(result, 2)
        if source.read_bytes() != data:
            problem = "build modified its source"
        self.record("source_output_collision", not problem, category="build", processes=[result], problem=problem)

        for name, variable in [("missing_clang", "RAVA_CLANG"), ("missing_runtime", "RAVA_RUNTIME_LIB")]:
            source, executable = self.new_source(data)
            env = dict(self.environment)
            env[variable] = str(executable.parent/"missing dependency")
            result = self.invoke(["build", source, "-o", executable], environment=env)
            problem = self.process_problem(result, 2)
            if executable.exists():
                problem = "failed build published an executable"
            self.record(name, not problem, category="build", processes=[result], problem=problem)

        empty_source, executable = self.new_source(b"# library\n")
        result = self.invoke(["build", empty_source, "-o", executable])
        problem = self.process_problem(result, 2)
        if executable.exists():
            problem = "library without main produced an executable"
        self.record("missing_entry", not problem, category="build", processes=[result], problem=problem)

        source, executable = self.new_source(data)
        with ThreadPoolExecutor(max_workers=2) as pool:
            futures = [pool.submit(self.invoke, ["build", source, "-o", executable]) for _ in range(2)]
            processes = [future.result() for future in futures]
        problem = ""
        if any(not p.completed for p in processes) or sorted(p.returncode for p in processes) != [0, 2]:
            problem = "concurrent publication must have one success and one output conflict"
        if not problem:
            ran = run_command([executable], cwd=executable.parent, timeout=self.timeout)
            processes.append(ran)
            if self.process_problem(ran) or ran.stdout != "42\n":
                problem = "published executable failed after concurrent build"
        self.record("concurrent_output_publication", not problem, category="build", processes=processes, problem=problem)

    def tool_failure_tests(self) -> None:
        if os.name != "posix":
            return
        for name, body in [
            ("compile_tool_failure", "#!/bin/sh\nprintf 'compiler failure' >&2\nexit 7\n"),
            ("tool_missing_artifact", "#!/bin/sh\nexit 0\n"),
        ]:
            data = program("42").encode()
            source, executable = self.new_source(data)
            tool = source.parent / "tool with spaces"
            tool.write_text(body)
            tool.chmod(0o700)
            env = dict(self.environment)
            env["RAVA_CLANG"] = str(tool)
            result = self.invoke(["build", source, "-o", executable, "--json"], environment=env)
            problem = self.process_problem(result, 2)
            if executable.exists() or source.read_bytes() != data:
                problem = "tool failure modified a protected file"
            remaining = {path.name for path in source.parent.iterdir()}
            if remaining != {source.name, tool.name}:
                problem = "tool failure left temporary build files"
            if not problem:
                try:
                    report = json.loads(result.stderr)
                    if report.get("success") is not False or result.stdout:
                        problem = "tool failure JSON/stream contract"
                except ValueError:
                    problem = "tool failure did not produce JSON"
            self.record(name, not problem, category="build", processes=[result], problem=problem)

    def evaluation_order_tests(self) -> None:
        if PROFILE_RANK[self.profile] < PROFILE_RANK["m01"]:
            return
        prefix = "def loop() ret Int =\n  return call loop()\ndef bit limit() ret Int =\n  return 255 + 1\ndef choose(left of Int, right of Int) ret Int =\n  return left\n"
        for name, call, expected in [
            ("written_right_argument_first", "call choose(right: call loop(), left: call bit limit())", "execution step"),
            ("written_left_argument_first", "call choose(left: call bit limit(), right: call loop())", "integer bit length"),
        ]:
            data = (prefix + program(call)).encode()
            source, executable = self.new_source(data)
            built = self.invoke(["build", source, "-o", executable])
            problem = self.process_problem(built)
            processes = [built]
            if not problem:
                env = {key: value for key, value in self.environment.items() if not key.startswith("RAVA_")}
                env.update({"RAVA_MAX_BITS": "8", "RAVA_MAX_STEPS": "100"})
                result = run_command([executable], cwd=source.parent, environment=env, timeout=self.timeout)
                processes.append(result)
                problem = self.process_problem(result, 70)
                if not problem and expected not in result.stderr:
                    problem = "argument evaluation order changed the first observed limit"
            self.record(name, not problem, category="evaluation_order", processes=processes, problem=problem,
                        source=data, rules=("R005", "R016"))

    def diagnostic_tests(self) -> None:
        for name, newline in [("lf", "\n"), ("crlf", "\r\n"), ("cr", "\r")]:
            data = ("# ação 🙂" + newline + program("true", newline=newline)).encode()
            source, _ = self.new_source(data)
            result = self.invoke(["check", source, "--json"])
            problem = self.process_problem(result, 1)
            if not problem:
                try:
                    report = json.loads(result.stderr)
                    error = next(d for d in report["diagnostics"] if d["code"] == "E_TYPE")
                    label = next(l for l in error["labels"] if l["primary"])
                    expected = data.index(b"true")
                    if report["success"] is not False or result.stdout:
                        problem = "source error JSON success/stream contract"
                    elif (label["start"], label["end"], label["line"], label["column"], label["utf16_column"]) != (expected, expected+4, 3, 10, 10):
                        problem = "diagnostic span or line mapping differs from original source"
                    elif error["source"] != str(source) or label["revision"] != 0:
                        problem = "diagnostic source/revision mapping differs"
                except (ValueError, KeyError, StopIteration, TypeError) as error:
                    problem = "missing structured type diagnostic: " + str(error)
            self.record("json_original_spans_"+name, not problem, category="diagnostics", processes=[result], problem=problem, source=data)
        for name, text, token in [
            ("condition_use_span", "def main() ret Int =\n  let flag be 1\n  let result be when flag then 42 otherwise 0\n  return result\n", b"flag"),
            ("branch_use_span", "def main() ret Int =\n  let other be false\n  let result be when true then 42 otherwise other\n  return result\n", b"other"),
        ]:
            data = text.encode()
            source, _ = self.new_source(data)
            result = self.invoke(["check", source, "--json"])
            problem = self.process_problem(result, 1)
            if not problem:
                try:
                    error = next(d for d in json.loads(result.stderr)["diagnostics"] if d["code"] == "E_TYPE")
                    label = next(l for l in error["labels"] if l["primary"])
                    start = data.rindex(token)
                    if (label["start"], label["end"]) != (start, start+len(token)):
                        problem = "type mismatch should identify the use expression"
                except (ValueError, KeyError, StopIteration, TypeError) as error:
                    problem = "missing structured type diagnostic: " + str(error)
            self.record(name, not problem, category="diagnostics", processes=[result], problem=problem, source=data)
        data = program("42").encode()
        source, _ = self.new_source(data)
        env = dict(self.environment)
        env["RAVA_CLANG"] = str(source.parent/"absent clang")
        env["RAVA_RUNTIME_LIB"] = str(source.parent/"absent runtime")
        result = self.invoke(["check", source, "--json"], environment=env)
        problem = self.process_problem(result)
        if not problem:
            try:
                if json.loads(result.stdout).get("success") is not True or result.stderr:
                    problem = "successful check JSON/stream contract"
            except ValueError:
                problem = "check did not produce JSON"
        self.record("check_independent_of_native_tools", not problem, category="diagnostics", processes=[result], problem=problem)
        malicious = b"def main() ret Int =\n  return true # \x1b[2J\n"
        source, _ = self.new_source(malicious)
        result = self.invoke(["check", source])
        problem = self.process_problem(result, 1)
        if "\x1b" in result.stderr or "\x1b" in result.stdout:
            problem = "terminal diagnostic contains a raw source escape sequence"
        self.record("terminal_control_escaping", not problem, category="diagnostics", processes=[result], problem=problem, source=malicious)

    def runtime_budget_tests(self) -> None:
        if self.profile != "m01":
            return
        cases = [
            ("native_bit_budget", program("255 + 1"), {"RAVA_MAX_BITS": "8"}, 70, "integer bit length"),
            ("native_live_value_budget", program("1 + 2"), {"RAVA_MAX_VALUES": "1"}, 70, "live integer value"),
            ("native_frame_budget", "def recurse(value of Int) ret Int =\n  return 1 + call recurse(value: value + 1)\n"+program("call recurse(value: 0)"), {"RAVA_MAX_FRAMES": "8"}, 70, "call frame"),
            ("native_step_budget", "def forever() ret Bool =\n  return call forever()\n"+program("call forever()", "Bool"), {"RAVA_MAX_STEPS": "1000"}, 70, "execution step"),
            ("tail_recursion_small_frame_budget", "def count(value of Int) ret Int =\n  return when value == 0 then 42 otherwise (call count(value: value - 1))\n"+program("call count(value: 100000)"), {"RAVA_MAX_FRAMES": "2", "RAVA_MAX_VALUES": "16"}, 0, "42\n"),
            ("invalid_zero_budget", program("42"), {"RAVA_MAX_BITS": "0"}, 70, "positive integer"),
        ]
        for name, text, overrides, status, expected in cases:
            data = text.encode()
            source, executable = self.new_source(data)
            built = self.invoke(["build", source, "-o", executable])
            problem = self.process_problem(built)
            processes = [built]
            if not problem:
                env = {k: v for k, v in self.environment.items() if not k.startswith("RAVA_")}
                env.update(overrides)
                result = run_command([executable], cwd=source.parent, environment=env, timeout=self.timeout)
                processes.append(result)
                problem = self.process_problem(result, status)
                if not problem and status == 0 and result.stdout != expected:
                    problem = "bounded tail-recursion result differs"
                if not problem and status != 0 and expected not in result.stderr:
                    problem = "runtime limit diagnostic differs"
            self.record(name, not problem, category="runtime", processes=processes, problem=problem, source=data,
                        rules=("R019", "R011"))

    def write_report(self) -> Dict[str, object]:
        counts = {status: sum(r["status"] == status for r in self.results) for status in ("passed", "failed", "skipped")}
        report: Dict[str, object] = {
            "date": datetime.now(timezone.utc).isoformat(),
            "profile": self.profile, "seed": self.seed,
            "generated_source_cases": self.generated,
            "generated_arithmetic_cases": self.generated if self.profile != "m02-values" else 0,
            "generated_string_cases": self.generated if self.profile == "m02-values" else 0,
            "malformed_generated_cases": self.malformed,
            "platform": {"system": platform.system(), "machine": platform.machine(), "python": platform.python_version()},
            "compiler": {"path": str(self.compiler), "sha256": hashlib.sha256(self.compiler.read_bytes()).hexdigest()},
            "runtime": {"path": str(self.runtime), "sha256": hashlib.sha256(self.runtime.read_bytes()).hexdigest()},
            "duration_seconds": time.monotonic() - self.started,
            "counts": counts, "success": counts["failed"] == 0 and counts["passed"] > 0,
            "results": self.results,
        }
        self.report.parent.mkdir(parents=True, exist_ok=True)
        temporary = self.report.with_name(self.report.name + f".{os.getpid()}.tmp")
        temporary.write_text(json.dumps(report, indent=2, ensure_ascii=False)+"\n", encoding="utf-8")
        temporary.replace(self.report)
        return report

    def run(self) -> Dict[str, object]:
        if not self.compiler.is_file() or not os.access(self.compiler, os.X_OK):
            raise ValueError(f"compiler executable is unavailable: {self.compiler}")
        if not self.runtime.is_file():
            raise ValueError(f"runtime archive is unavailable: {self.runtime}")
        with tempfile.TemporaryDirectory(prefix="rava qualification ") as directory:
            self.root = Path(directory)
            for case in curated_cases():
                self.source_test(case)
            rng = random.Random(self.seed)
            for i in range(self.generated):
                expression, value = arithmetic(rng)
                self.source_test(source_case(f"generated_arithmetic_{i:04}", program(expression),
                                            output=str(value)+"\n", rules=("R009", "R010")))
            self.budget_tests()
            self.diagnostic_tests()
            self.runtime_budget_tests()
            self.build_boundary_tests()
            self.tool_failure_tests()
            self.evaluation_order_tests()
            self.malformed_tests()
        return self.write_report()


def main(arguments: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--compiler", type=Path, required=True)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--profile", choices=PROFILE_RANK, default="m01")
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--generated", type=int, default=64)
    parser.add_argument("--malformed", type=int, default=256)
    parser.add_argument("--seed", type=int, default=SEED)
    parser.add_argument("--timeout", type=float, default=20.0)
    args = parser.parse_args(arguments)
    if args.generated < 0 or args.malformed < 0 or args.timeout <= 0:
        parser.error("case counts must be non-negative and timeout must be positive")
    qualifier = Qualification(args.compiler, args.runtime, args.report, profile=args.profile,
                              timeout=args.timeout, seed=args.seed,
                              generated=args.generated, malformed=args.malformed)
    try:
        report = qualifier.run()
    except (OSError, ValueError) as error:
        print(f"qualification: {error}", file=sys.stderr)
        return 2
    print(json.dumps({"success": report["success"], "counts": report["counts"], "report": str(args.report)}, indent=2))
    return 0 if report["success"] else 1


if __name__ == "__main__":
    sys.exit(main())
