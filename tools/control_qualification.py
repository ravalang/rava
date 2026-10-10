#!/usr/bin/env python3
"""Native scalar-match and lexical-exit qualification against independent cases."""
from __future__ import annotations
import argparse
import json
from dataclasses import dataclass
from fractions import Fraction
from pathlib import Path
import random
import sys
import tempfile
import textwrap
from typing import List, Optional, Sequence, Tuple
from native_qualification import PROFILE_RANK, Qualification, SourceCase, SEED, source_case, run_command
from value_qualification import literal

PROFILE = "m02-control"
PROFILE_RANK.setdefault(PROFILE, 4)


def function(body: str, result: str = "Int", name: str = "main", parameters: str = "") -> str:
    return f"def {name}({parameters}) ret {result} =\n" + textwrap.indent(textwrap.dedent(body).strip()+"\n", "  ")


def match(subject: str, arms: Sequence[Tuple[str, str]]) -> str:
    return "when " + subject + "\n" + "".join("  " + pattern + ("\n" if pattern == "otherwise" else " then\n") + textwrap.indent(body.rstrip()+"\n", "    ") for pattern, body in arms)


def returning(subject: str, arms: Sequence[Tuple[str, str]], result: str = "Int") -> str:
    return function("return " + match(subject, arms), result)


def control_cases() -> List[SourceCase]:
    cases: List[SourceCase] = []
    def good(name: str, source: str, result: str = "42\n") -> None:
        cases.append(source_case(name, source, profile=PROFILE, output=result, rules=("R017", "R018", "R020", "R021", "R023", "R070")))
    def bad(name: str, source: str, diagnostic: str) -> None:
        cases.append(source_case(name, source, profile=PROFILE, diagnostic=diagnostic, rules=("R020", "R021", "R023", "R026", "R070")))

    good("match_bool_true", returning("true", [("is true", "yield 42"), ("is false", "yield 0")]))
    good("match_bool_false", returning("false", [("is true", "yield 0"), ("is false", "yield 42")]))
    good("match_bool_reversed", returning("true", [("is false", "yield 0"), ("is true", "yield 42")]))
    good("match_unit", returning("()", [("is ()", "yield 42")]))
    good("match_wildcard", returning("40", [("is anything", "yield 42")]))
    good("match_int_fallback", returning("99", [("is 1", "yield 1"), ("otherwise", "yield 42")]))
    good("match_int_negative", returning("-42", [("is -42", "yield 42"), ("otherwise", "yield 0")]))
    good("match_hex", returning("255", [("is 0xFF", "yield 42"), ("otherwise", "yield 0")]))
    good("match_large_integer", returning("123456789012345678901234567890", [("is 123456789012345678901234567890", "yield 42"), ("otherwise", "yield 0")]))
    good("match_number_exact", returning("0.1 + 0.2", [("is 0.3000", "yield 42"), ("otherwise", "yield 0")]))
    good("match_number_exponent", returning("0.5", [("is 5.0e-1", "yield 42"), ("otherwise", "yield 0")]))
    good("match_unicode", returning('"ação🙂"', [('is "a\\u{e7}ão\\u{1f642}"', "yield 42"), ("otherwise", "yield 0")]))
    good("match_string_normalization_distinct", returning('"e\\u{301}"', [('is "é"', "yield 0"), ("otherwise", "yield 42")]))
    good("match_embedded_nul", returning('"a\\u{0}b"', [('is "a\\u{0}b"', "yield 42"), ("otherwise", "yield 0")]))
    good("match_number_result", returning("true", [("is true", "yield 0.1 + 0.2"), ("is false", "yield 0.0")], "Number"), "3/10\n")
    good("match_string_result", returning("true", [("is true", 'yield "Olá"'), ("is false", 'yield "Adeus"')], "String"), "Olá\n")
    good("match_bool_result", returning("42", [("is 42", "yield true"), ("otherwise", "yield false")], "Bool"), "true\n")
    good("match_unit_result", returning("42", [("is 42", "yield ()"), ("otherwise", "yield ()")], "Unit"), "")
    good("match_conditional_subject", returning("when true then 1 otherwise 2", [("is 1", "yield 42"), ("otherwise", "yield 0")]))
    good("match_parenthesized_subject", returning("(when false then 1 otherwise 2)", [("is 2", "yield 42"), ("otherwise", "yield 0")]))
    good("guard_false_falls_through", returning("42", [("is 42 where false", "yield 0"), ("is 42", "yield 42"), ("otherwise", "yield 1")]))
    good("guard_true_selects", returning("42", [("is 42 where true", "yield 42"), ("otherwise", "yield 0")]))
    good("guard_wildcard_order", returning("false", [("is anything where false", "yield 0"), ("is false", "yield 42"), ("is true", "yield 1")]))
    good("guard_repeated_literal", returning("42", [("is 42 where false", "yield 0"), ("is 42 where true", "yield 42"), ("otherwise", "yield 1")]))
    predicate = function("return value >= 40", "Bool", "suitable", "value of Int")
    good("guard_pure_function", predicate + returning("42", [("is anything where call suitable(value: 42)", "yield 42"), ("otherwise", "yield 0")]))
    diverges_bool = function("return call forever()", "Bool", "forever")
    good("guard_unmatched_pattern_skips_guard", diverges_bool + returning("2", [("is 1 where call forever()", "yield 0"), ("otherwise", "yield 42")]))
    good("guard_selected_arm_skips_later_guards", diverges_bool + returning("1", [("is 1", "yield 42"), ("is anything where call forever()", "yield 0"), ("otherwise", "yield 1")]))
    diverges_int = function("return call forever()", "Int", "forever")
    good("match_unselected_body_is_not_evaluated", diverges_int + returning("true", [("is true", "yield 42"), ("is false", "yield call forever()")]))
    good("match_arm_local", returning("true", [("is true", "let value be 40\nyield value + 2"), ("is false", "let value be 1\nyield value")]))
    good("match_arm_shadowing", function("let value be 40\nlet chosen be " + match("true", [("is true", "let value be 2\nyield value"), ("is false", "yield value")]) + "return value + chosen"))
    subject_preserved = function("return " + match("true", [("is true", "yield it"), ("is false", "yield 0")]), "Int", "identity", "value of Int")
    good("match_preserves_function_subject", subject_preserved + function("return call identity(value: 42)"))
    good("match_preserves_pipeline_subject", function("return take 40\n  then " + match("true", [("is true", "yield it + 2"), ("is false", "yield 0")]).replace("\n", "\n  ").rstrip()+"\n  yield it"))
    nested = match("false", [("is true", "yield 0"), ("is false", "yield 40")])
    good("match_nested_yield", returning("true", [("is true", "let value be " + nested + "yield value + 2"), ("is false", "yield 0")]))
    good("match_yield_nested_match", returning("true", [("is true", "yield " + match("false", [("is true", "yield 0"), ("is false", "yield 42")])), ("is false", "yield 0")]))
    good("match_yield_nested_pipeline", returning("true", [("is true", "yield take 20\n  then it + 1\n  yield it * 2"), ("is false", "yield 0")]))
    good("match_early_return_one_arm", function("let chosen be " + match("true", [("is true", "return 42"), ("is false", 'yield "local"')]) + "return 0"))
    good("match_early_return_other_arm", function("let chosen be " + match("false", [("is true", 'yield "local"'), ("is false", "return 42")]) + "return 0"))
    good("match_all_return_binding", function("let diverged as String be " + match("true", [("is true", "return 42"), ("is false", "return 0")])))
    good("match_all_return_statement", function(match("true", [("is true", "return 42"), ("is false", "return 0")])))
    good("match_statement_unit_yields", function(match("true", [("is true", "yield ()"), ("is false", "yield ()")]) + "return 42"))
    good("match_perform_unit_yields", function("perform " + match("true", [("is true", "yield ()"), ("is false", "yield ()")]) + "return 42"))
    good("match_perform_early_return", function("perform " + match("true", [("is true", "return 42"), ("is false", "yield ()")]) + "return 0"))
    early_stage = match("true", [("is true", "return 42"), ("is false", "yield 1")])
    good("pipeline_stage_early_return", diverges_int + function("return take 7\n  then " + early_stage.replace("\n", "\n  ").rstrip() + "\n  then call forever()\n  yield it"))
    good("pipeline_final_early_return", function("return take 7\n  yield " + early_stage.replace("\n", "\n  ").rstrip()))
    good("nested_match_function_return", returning("true", [("is true", "yield " + match("false", [("is true", "yield 0"), ("is false", "return 42")])), ("is false", "yield 0")]))
    recurse = function("return " + match("value", [("is 0", "yield 42"), ("otherwise", "yield call countdown(value: value - 1)")]), "Int", "countdown", "value of Int")
    good("match_yield_tail_recursion", recurse + function("return call countdown(value: 100000)"))
    recurse = function(match("value", [("is 0", "return 42"), ("otherwise", "return call countdown(value: value - 1)")]), "Int", "countdown", "value of Int")
    good("match_return_tail_recursion", recurse + function("return call countdown(value: 100000)"))
    guarded_subject = function("return " + match("true", [("is anything where it > 40", "yield it"), ("otherwise", "yield 0")]), "Int", "choose", "value of Int")
    good("guard_preserves_subject", guarded_subject + function("return call choose(value: 42)"))
    source = returning("true", [("is true", "yield 42"), ("is false", "yield 0")])
    for name, newline in [("crlf", "\r\n"), ("bare_cr", "\r")]: good("match_" + name, source.replace("\n", newline))
    good("match_final_newline_optional", source.rstrip())

    bad("statement_match_arm_requires_completion", function(match("true", [("is true", "let value be 1"), ("is false", "yield ()")]) + "return 42"), "E_MISSING_RETURN")
    bad("nested_statement_match_arm_requires_completion", returning("true", [("is true", match("false", [("is true", "yield ()"), ("is false", "yield ()")])), ("is false", "yield 0")]), "E_MISSING_RETURN")
    bad("match_incomplete_bool", returning("true", [("is true", "yield 42")]), "E_EXHAUSTIVE")
    bad("match_incomplete_int", returning("42", [("is 42", "yield 42")]), "E_EXHAUSTIVE")
    bad("match_incomplete_number", returning("0.5", [("is 0.50", "yield 42")]), "E_EXHAUSTIVE")
    bad("match_incomplete_string", returning('"a"', [('is "a"', "yield 42")]), "E_EXHAUSTIVE")
    bad("guard_is_not_coverage", returning("true", [("is true where true", "yield 42"), ("is false", "yield 0")]), "E_EXHAUSTIVE")
    bad("guard_wildcard_is_not_coverage", returning("42", [("is anything where true", "yield 42")]), "E_EXHAUSTIVE")
    bad("match_duplicate_bool", returning("true", [("is true", "yield 42"), ("is true", "yield 0"), ("is false", "yield 0")]), "E_UNREACHABLE")
    bad("match_duplicate_hex", returning("42", [("is 42", "yield 1"), ("is 0x2A", "yield 2"), ("otherwise", "yield 3")]), "E_UNREACHABLE")
    bad("match_duplicate_negative_zero", returning("0", [("is -0", "yield 1"), ("is 0", "yield 2"), ("otherwise", "yield 3")]), "E_UNREACHABLE")
    bad("match_duplicate_number", returning("0.5", [("is 0.50", "yield 1"), ("is 5.0e-1", "yield 2"), ("otherwise", "yield 3")]), "E_UNREACHABLE")
    bad("match_duplicate_unicode", returning('"é"', [('is "é"', "yield 1"), ('is "\\u{e9}"', "yield 2"), ("otherwise", "yield 3")]), "E_UNREACHABLE")
    bad("match_after_wildcard", returning("true", [("is anything", "yield 42"), ("is false", "yield 0")]), "E_UNREACHABLE")
    bad("match_fallback_after_closed_coverage", returning("true", [("is true", "yield 42"), ("is false", "yield 0"), ("otherwise", "yield 1")]), "E_UNREACHABLE")
    bad("match_guard_after_covered_pattern", returning("true", [("is true", "yield 42"), ("is true where false", "yield 0"), ("is false", "yield 0")]), "E_UNREACHABLE")
    bad("match_guard_requires_bool", returning("42", [("is 42 where 1", "yield 42"), ("otherwise", "yield 0")]), "E_TYPE")
    effectful = "def condition() ret Bool requires [Console] =\n  return true\n"
    bad("match_guard_requires_purity", effectful + function("return " + match("true", [("is anything where call condition()", "yield 42"), ("otherwise", "yield 0")])).replace("ret Int =", "ret Int requires [Console] ="), "E_EFFECT")
    bad("match_pattern_type_bool", returning("true", [("is 1", "yield 42"), ("otherwise", "yield 0")]), "E_TYPE")
    bad("match_pattern_type_int_number", returning("1", [("is 1.0", "yield 42"), ("otherwise", "yield 0")]), "E_TYPE")
    bad("match_yield_type_agreement", returning("true", [("is true", "yield 42"), ("is false", 'yield "wrong"')]), "E_TYPE")
    bad("match_return_type", returning("true", [("is true", "return false"), ("is false", "yield 0")]), "E_TYPE")
    bad("match_arm_fallthrough", returning("true", [("is true", "let value be 42"), ("is false", "yield 0")]), "E_MISSING_RETURN")
    bad("match_unreachable_after_yield", returning("true", [("is true", "yield 42\nlet value be 1"), ("is false", "yield 0")]), "E_UNREACHABLE")
    bad("match_unreachable_after_return", returning("true", [("is true", "return 42\nyield 0"), ("is false", "yield 0")]), "E_UNREACHABLE")
    bad("match_duplicate_arm_binding", returning("true", [("is true", "let value be 1\nlet value be 2\nyield value"), ("is false", "yield 0")]), "E_SCOPE")
    bad("match_arm_binding_escape", function("let chosen be " + match("true", [("is true", "let hidden be 42\nyield hidden"), ("is false", "yield 0")]) + "return hidden"), "E_SCOPE")
    bad("match_no_subject_introduced", returning("42", [("is anything", "yield it")]), "E_SUBJECT")
    bad("match_guard_no_subject_introduced", returning("42", [("is anything where it > 0", "yield 42"), ("otherwise", "yield 0")]), "E_SUBJECT")
    bad("match_unreachable_after_all_returns", function(match("true", [("is true", "return 42"), ("is false", "return 0")]) + "return 1"), "E_UNREACHABLE")
    bad("match_perform_value_is_not_unit", function("perform " + match("true", [("is true", "yield 42"), ("is false", "yield 0")]) + "return 1"), "E_TYPE")
    for keyword in ["yield 42", "skip", "stop", "next with 42", "finish with 42"]:
        bad("exit_without_target_"+keyword.split()[0], function(keyword), "E_EXIT_TARGET")
    bad("match_skip_without_loop", returning("true", [("is true", "skip"), ("is false", "yield 0")]), "E_EXIT_TARGET")
    bad("match_otherwise_needs_preceding_arm", function("return when 1\n  otherwise\n    yield 42"), "E_PARSE")
    bad("match_expression_pattern", returning("42", [("is 20 + 22", "yield 42"), ("otherwise", "yield 0")]), "E_PARSE")
    bad("match_negative_decimal_pattern", returning("-0.5", [("is -0.5", "yield 42"), ("otherwise", "yield 0")]), "E_PARSE")
    bad("match_otherwise_then", function("return when 1\n  is 1 then\n    yield 42\n  otherwise then\n    yield 0"), "E_PARSE")
    return cases


@dataclass(frozen=True)
class GeneratedMatch:
    case: SourceCase
    subject: object
    patterns: Tuple[Tuple[object, bool, int], ...]
    fallback: int

    def expected(self) -> int:
        return next((value for pattern, guard, value in self.patterns if pattern == self.subject and guard), self.fallback)


def generated_match(rng: random.Random, index: int) -> GeneratedMatch:
    domain = rng.choice(["Int", "Number", "String"])
    if domain == "Int":
        raw = list(range(-10, 11)); encode = str
    elif domain == "Number":
        raw = [Fraction(i, 10) for i in range(21)]; encode = lambda x: f"{x.numerator*10//x.denominator//10}.{x.numerator*10//x.denominator%10}"
    else:
        raw = ["", "a", "aa", "é", "e\u0301", "🙂", "\0", "\t", "left", "right"]; encode = literal
    chosen = rng.choice(raw)
    selected = rng.sample(raw, rng.randrange(1, min(len(raw), 7)))
    arms = []; oracle = []
    for pattern in selected:
        guard = rng.choice([None, False, True]); value = rng.randrange(-1000, 1001)
        suffix = "" if guard is None else " where " + str(guard).lower()
        arms.append(("is " + encode(pattern) + suffix, f"yield {value}"))
        oracle.append((pattern, guard is not False, value))
    fallback = rng.randrange(-1000, 1001)
    arms.append(("otherwise", f"yield {fallback}"))
    expected = next((value for pattern, guard, value in oracle if pattern == chosen and guard), fallback)
    case = source_case(f"generated_match_{index:04}", returning(encode(chosen), arms), profile=PROFILE, output=f"{expected}\n", rules=("R023",))
    return GeneratedMatch(case, chosen, tuple(oracle), fallback)


def span_cases():
    return [
        ("match_pattern_span", returning("42", [("is true", "yield 42"), ("otherwise", "yield 0")]), "E_TYPE", b"true"),
        ("match_duplicate_span", returning("42", [("is 42", "yield 1"), ("is 0x2A", "yield 2"), ("otherwise", "yield 3")]), "E_UNREACHABLE", b"is 0x2A"),
        ("match_guard_reference_span", function("let condition be 1\nreturn " + match("true", [("is anything where condition", "yield 42"), ("otherwise", "yield 0")])), "E_TYPE", b"condition"),
        ("match_yield_reference_span", function('let text be "bad"\nlet chosen be ' + match("true", [("is true", "yield 42"), ("is false", "yield text")]) + "return chosen"), "E_TYPE", b"text"),
        ("match_unknown_arm_name_span", returning("true", [("is true", "yield missing"), ("is false", "yield 0")]), "E_SCOPE", b"missing"),
        ("match_exhaustive_subject_span", returning("true", [("is true", "yield 42")]), "E_EXHAUSTIVE", b"true"),
    ]


class ControlQualification(Qualification):
    def diagnostic_span_tests(self):
        for name, text, code, token in span_cases():
            for ending, separator in [("lf", "\n"), ("crlf", "\r\n"), ("cr", "\r")]:
                data = ("# ação 🙂\n" + text).replace("\n", separator).encode()
                source, _ = self.new_source(data)
                observed = self.invoke(["check", source, "--json"])
                problem = self.process_problem(observed, 1)
                if not problem:
                    try:
                        report = json.loads(observed.stderr)
                        diagnostic = next(d for d in report["diagnostics"] if d["code"] == code)
                        primary = next(label for label in diagnostic["labels"] if label["primary"])
                        start = data.index(token) if name == "match_exhaustive_subject_span" else data.rindex(token)
                        if (primary["start"], primary["end"]) != (start, start + len(token)):
                            problem = "diagnostic does not identify the expected source expression"
                        elif data[primary["start"]:primary["end"]] != token:
                            problem = "diagnostic slice differs from original bytes"
                        elif diagnostic["source"] != str(source) or report["success"] is not False:
                            problem = "diagnostic source/report identity differs"
                    except (ValueError, KeyError, TypeError, StopIteration) as error:
                        problem = "missing structured diagnostic: " + str(error)
                self.record(name + "_" + ending, not problem, category="diagnostics", processes=[observed], problem=problem, source=data)

    def control_budget_tests(self):
        cases = [
            ("match_arm_limit", returning("42", [("is " + str(i), "yield " + str(i)) for i in range(128)] + [("otherwise", "yield 0")])),
            ("match_guard_block_limit", returning("42", [("is " + str(i) + " where true", "yield " + str(i)) for i in range(100)] + [("otherwise", "yield 0")])),
        ]
        inner = "yield 42"
        for _ in range(128): inner = "yield " + match("true", [("is anything", inner)])
        cases.append(("match_nesting_limit", function("return " + match("true", [("is anything", inner)]))))
        for name, text in cases:
            data = text.encode(); source, _ = self.new_source(data)
            observed = self.invoke(["check", source, "--json"], timeout=5)
            problem = self.diagnostic_problem(observed, "E_LIMIT")
            self.record(name, not problem, category="budgets", processes=[observed], problem=problem, source=data)

    def bounded_control_tests(self):
        recursive = function("return " + match("value", [("is 0", "yield 42"), ("otherwise", "yield call countdown(value: value - 1)")]), "Int", "countdown", "value of Int")
        forever = function("return call forever()", "Bool", "forever")
        cases = [
            ("match_tail_single_runtime_frame", recursive + function("return call countdown(value: 100000)"), {"RAVA_MAX_FRAMES": "1", "RAVA_MAX_VALUES": "8", "RAVA_MAX_HEAP_BYTES": "2048"}, 0, "42\n", ""),
            ("match_skips_unmatched_divergent_guard", forever + returning("2", [("is 1 where call forever()", "yield 0"), ("otherwise", "yield 42")]), {"RAVA_MAX_STEPS": "100"}, 0, "42\n", ""),
            ("match_selected_divergent_guard", forever + returning("1", [("is 1 where call forever()", "yield 0"), ("otherwise", "yield 42")]), {"RAVA_MAX_STEPS": "100"}, 70, "", "execution step"),
        ]
        for name, text, limits, status, stdout, diagnostic in cases:
            data = text.encode(); source, executable = self.new_source(data)
            built = self.invoke(["build", source, "-o", executable]); processes = [built]
            problem = self.process_problem(built)
            if not problem:
                environment = {k: v for k, v in self.environment.items() if not k.startswith("RAVA_")}
                environment.update(limits)
                result = run_command([executable], environment=environment, cwd=source.parent, timeout=self.timeout)
                processes.append(result); problem = self.process_problem(result, status)
                if not problem and result.stdout != stdout: problem = "control transfer produced the wrong value"
                if not problem and diagnostic not in result.stderr: problem = "wrong first runtime operation reached its budget"
            self.record(name, not problem, category="runtime_control", processes=processes, problem=problem, source=data)

    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():
            raise ValueError("compiler and runtime artifacts are required")
        with tempfile.TemporaryDirectory(prefix="rava control ") as directory:
            self.root = Path(directory)
            for case in control_cases(): self.source_test(case)
            self.diagnostic_span_tests()
            self.control_budget_tests()
            self.bounded_control_tests()
            rng = random.Random(self.seed)
            for index in range(self.generated): self.source_test(generated_match(rng, index).case)
            if self.malformed: self.malformed_tests([case.source for case in control_cases() if case.output is not None])
        report = self.write_report()
        report["generated_match_cases"] = self.generated
        report["generated_arithmetic_cases"] = 0
        self.report.write_text(json.dumps(report, indent=2, ensure_ascii=False)+"\n", encoding="utf-8")
        return report


def main(arguments: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, required=True)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--generated", type=int, default=128)
    parser.add_argument("--malformed", type=int, default=512)
    parser.add_argument("--seed", type=int, default=SEED)
    parser.add_argument("--timeout", type=float, default=20)
    args = parser.parse_args(arguments)
    if args.generated < 0 or args.malformed < 0 or args.timeout <= 0: parser.error("positive timeout and non-negative case counts required")
    q = ControlQualification(args.compiler, args.runtime, args.report, profile=PROFILE, timeout=args.timeout, seed=args.seed, generated=args.generated, malformed=args.malformed)
    try: report = q.run()
    except (ValueError, OSError) as error:
        print(f"control qualification: {error}", file=sys.stderr); return 2
    print(report["counts"])
    return 0 if report["success"] else 1


if __name__ == "__main__": sys.exit(main())
