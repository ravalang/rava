#!/usr/bin/env python3
"""Native scalar matching, ordered guards, and lexical control-flow qualification."""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import random
import sys
import tempfile
from typing import List, Optional, Sequence, Tuple
from native_qualification import Qualification, SEED, SourceCase, program, source_case, run_command


def match_program(subject: str, arms: Sequence[Tuple[str, str]], result_type: str = "Int") -> str:
    text = f"def main() ret {result_type} =\n  return when {subject}\n"
    for pattern, value in arms:
        header = "otherwise" if pattern == "otherwise" else pattern + " then"
        text += f"    {header}\n      yield {value}\n"
    return text


def matching_cases() -> List[SourceCase]:
    cases: List[SourceCase] = []
    def add(name: str, text: str, output: str = None, diagnostic: str = None):
        cases.append(source_case(name, text, profile="m02-matching", output=output,
                                 diagnostic=diagnostic, rules=("R017", "R020", "R021", "R023", "R029")))
    for name, subject, patterns, expected, result in [
        ("match_bool", "true", [("is true", "42"), ("is false", "0")], "42\n", "Int"),
        ("match_false", "false", [("is true", "0"), ("is false", "42")], "42\n", "Int"),
        ("match_unit", "()", [("is ()", "42")], "42\n", "Int"),
        ("match_int", "42", [("is 0", "0"), ("is 42", "42"), ("otherwise", "-1")], "42\n", "Int"),
        ("match_default", "44", [("is 42", "0"), ("otherwise", "42")], "42\n", "Int"),
        ("match_negative_hex", "-255", [("is -0xFF", "42"), ("otherwise", "0")], "42\n", "Int"),
        ("match_large_int", str(2**180), [("is 0x"+format(2**180,"x"), "42"), ("otherwise", "0")], "42\n", "Int"),
        ("match_number_exact", "0.1 + 0.2", [("is 0.30", "42"), ("otherwise", "0")], "42\n", "Int"),
        ("match_number_spellings", "1.0e-40", [("is 0.10e-39", "42"), ("otherwise", "0")], "42\n", "Int"),
        ("match_string", '"Olá 🙂"', [('is "Ol\\u{e1} \\u{1f642}"', "42"), ("otherwise", "0")], "42\n", "Int"),
        ("match_string_not_normalized", '"é"', [('is "e\\u{301}"', "0"), ("otherwise", "42")], "42\n", "Int"),
        ("match_wildcard_only", "42", [("is anything", "42")], "42\n", "Int"),
        ("match_guard", "42", [("is 42 where false", "0"), ("is 42 where true", "42"), ("otherwise", "-1")], "42\n", "Int"),
        ("match_guarded_wildcard", "42", [("is anything where false", "0"), ("is anything where true", "42"), ("otherwise", "-1")], "42\n", "Int"),
        ("match_conditional_guard", "42", [("is anything where when false then false otherwise true", "42"), ("otherwise", "0")], "42\n", "Int"),
        ("match_conditional_scrutinee", "when true then 42 otherwise 0", [("is 42", "42"), ("otherwise", "0")], "42\n", "Int"),
        ("match_number_result", "true", [("is true", "0.1 + 0.2"), ("is false", "0.0")], "3/10\n", "Number"),
        ("match_string_result", "false", [("is true", '"no"'), ("is false", '"yes"')], "yes\n", "String"),
    ]:
        add(name, match_program(subject, patterns, result), expected)
    mixed = "def tested(value of Bool) ret Int =\n  let selected be when value\n    is true then\n      return 41\n    is false then\n      yield 40\n  return selected + 2\n"
    add("match_mixed_return", mixed + program("call tested(value: true)"), "41\n")
    add("match_mixed_yield", mixed + program("call tested(value: false)"), "42\n")
    add("match_all_return_statement", "def main() ret Int =\n  when true\n    is true then\n      return 42\n    is false then\n      return 0\n", "42\n")
    add("match_unit_statement", "def main() ret Int =\n  when true\n    is true then\n      yield ()\n    is false then\n      yield ()\n  return 42\n", "42\n")
    add("match_scope_restore", "def main() ret Int =\n  let original be 20\n  let value be when true\n    is true then\n      let original be 22\n      yield original\n    is false then\n      let original be 0\n      yield original\n  return value + original\n", "42\n")
    add("match_keeps_subject", "def tested(value of Int) ret Int =\n  return when 0\n    is 0 then\n      yield it\n    otherwise\n      yield 0\n" + program("call tested(value: 42)"), "42\n")
    add("match_nested_yield_targets", "def main() ret Int =\n  return when true\n    is true then\n      let inner be when false\n        is true then\n          yield 0\n        is false then\n          yield 40\n      yield inner + 2\n    is false then\n      yield 0\n", "42\n")
    add("match_nested_return", "def main() ret Int =\n  return when true\n    is true then\n      let inner be when false\n        is true then\n          yield 0\n        is false then\n          return 42\n      yield inner\n    is false then\n      yield 0\n", "42\n")
    add("match_yield_nested_block", "def main() ret Int =\n  return when true\n    is true then\n      yield when false\n        is true then\n          yield 0\n        is false then\n          yield 42\n    is false then\n      yield 0\n", "42\n")
    pipeline = "def calculate(value of Int) ret Int =\n  return take value\n    then when it\n      is 0 then\n        return 7\n      otherwise\n        yield it * 7\n    then it + 1\n    yield it\n"
    add("match_pipeline_local", pipeline+program("call calculate(value: 6)"), "43\n")
    add("match_pipeline_early_return", pipeline+program("call calculate(value: 0)"), "7\n")
    add("match_pipeline_nested", "def main() ret Int =\n  return take 5\n    then when it\n      is anything then\n        yield take it\n          then it + 1\n          yield it * 7\n    yield it\n", "42\n")
    add("match_pipeline_all_return", "def forever(value of Int) ret Int =\n  return call forever(value: value)\ndef main() ret Int =\n  return take 1\n    then when it\n      is anything then\n        return 42\n    then call forever(value: it)\n    yield it\n", "42\n")
    forever = "def forever() ret Bool =\n  return call forever()\n"
    add("match_guard_only_after_pattern", forever + match_program("42", [("is 0 where call forever()", "0"), ("otherwise", "42")]), "42\n")
    add("match_stops_after_selected_arm", forever + match_program("true", [("is true", "42"), ("is false where call forever()", "0"), ("is false", "0")]), "42\n")
    tail = "def count(value of Int) ret Int =\n  return when value\n    is 0 then\n      yield 42\n    otherwise\n      yield call count(value: value - 1)\n"+program("call count(value: 100000)")
    add("match_tail", tail, "42\n")
    add("match_crlf", match_program("true", [("is anything", "42")]).replace("\n", "\r\n"), "42\n")
    add("match_bare_cr", match_program("true", [("is anything", "42")]).replace("\n", "\r"), "42\n")
    add("match_no_final_newline", match_program("true", [("is anything", "42")]).rstrip("\n"), "42\n")
    for name, text, diagnostic in [
        ("match_incomplete", match_program("true", [("is true", "42")]), "E_EXHAUSTIVE"),
        ("match_int_incomplete", match_program("42", [("is 42", "42")]), "E_EXHAUSTIVE"),
        ("match_guard_incomplete", match_program("true", [("is true where true", "42"), ("is false", "0")]), "E_EXHAUSTIVE"),
        ("match_unit_guard_incomplete", match_program("()", [("is () where true", "42")]), "E_EXHAUSTIVE"),
        ("match_after_wildcard", match_program("42", [("is anything", "42"), ("is 0", "0")]), "E_UNREACHABLE"),
        ("match_redundant_otherwise", match_program("true", [("is true", "42"), ("is false", "0"), ("otherwise", "0")]), "E_UNREACHABLE"),
        ("match_duplicate_hex", match_program("255", [("is 0xFF", "42"), ("is 255", "0"), ("otherwise", "0")]), "E_UNREACHABLE"),
        ("match_duplicate_number", match_program("0.5", [("is 0.50", "42"), ("is 5.0e-1", "0"), ("otherwise", "0")]), "E_UNREACHABLE"),
        ("match_duplicate_signed_zero", match_program("0", [("is -0", "42"), ("is 0", "0"), ("otherwise", "0")]), "E_UNREACHABLE"),
        ("match_duplicate_string", match_program('"é"', [('is "é"', "42"), ('is "\\u{e9}"', "0"), ("otherwise", "0")]), "E_UNREACHABLE"),
        ("match_guard_wrong_type", match_program("42", [("is 0 where 1", "0"), ("otherwise", "42")]), "E_TYPE"),
        ("match_pattern_wrong_type", match_program("42", [("is true", "0"), ("otherwise", "42")]), "E_TYPE"),
        ("match_mixed_result", 'def main() ret Int =\n  let selected be when true\n    is true then\n      yield 42\n    is false then\n      yield "wrong"\n  return selected\n', "E_TYPE"),
        ("match_arm_fallthrough", "def main() ret Int =\n  return when true\n    is anything then\n      let value be 42\n", "E_MISSING_RETURN"),
        ("match_after_yield", "def main() ret Int =\n  return when true\n    is anything then\n      yield 42\n      return 0\n", "E_UNREACHABLE"),
        ("match_scope_escape", "def main() ret Int =\n  let selected be when true\n    is anything then\n      let local be 42\n      yield local\n  return local\n", "E_SCOPE"),
        ("match_duplicate_local", "def main() ret Int =\n  return when true\n    is anything then\n      let local be 42\n      let local be 1\n      yield local\n", "E_SCOPE"),
        ("match_bare_value_discard", "def main() ret Int =\n  when true\n    is anything then\n      yield 42\n  return 0\n", "E_TYPE"),
        ("match_yield_without_target", "def main() ret Int =\n  yield 42\n", "E_EXIT_TARGET"),
        ("match_return_wrong_type", 'def main() ret Int =\n  let selected be when true\n    is true then\n      return "wrong"\n    is false then\n      yield 42\n  return selected\n', "E_TYPE"),
        ("match_effectful_guard", "def effect() ret Bool requires [Console] =\n  return true\ndef tested(value of Int) ret Int requires [Console] =\n  return when value\n    is 0 where call effect() then\n      yield 0\n    otherwise\n      yield 42\n", "E_EFFECT"),
        ("match_otherwise_only", "def main() ret Int =\n  return when true\n    otherwise\n      yield 42\n", "E_PARSE"),
        ("match_negative_number_pattern", match_program("-1.0", [("is -1.0", "42"), ("otherwise", "0")]), "E_PARSE"),
        ("match_guard_without_then", "def main() ret Int =\n  return when true\n    is true where true\n      yield 42\n    is false then\n      yield 0\n", "E_PARSE"),
    ]:
        add(name, text, diagnostic=diagnostic)
    add("match_statement_completion", "def main() ret Int =\n  when true\n    is true then\n      perform ()\n      yield ()\n    is false then\n      perform ()\n      yield ()\n  return 42\n", "42\n")
    for keyword in ["skip", "stop", "next with 1", "finish with 1"]:
        add("match_invalid_exit_"+keyword.split()[0], "def main() ret Int =\n  return when true\n    is anything then\n      "+keyword+"\n", diagnostic="E_EXIT_TARGET")
    return cases


def generated_case(rng: random.Random, index: int) -> SourceCase:
    values = rng.sample(range(-500, 501), 8)
    subject = rng.choice(values+[2000])
    choices = []
    expected = -1
    for position, value in enumerate(values):
        accepted = bool(rng.randrange(2))
        spelling = str(value) if rng.randrange(2) else ("-" if value < 0 else "")+"0x"+format(abs(value),"x")
        choices.append((f"is {spelling} where {'true' if accepted else 'false'}", str(position)))
        if value == subject and accepted: expected = position
    choices.append(("otherwise", "-1"))
    return source_case(f"generated_match_{index:04}", match_program(str(subject), choices),
                       profile="m02-matching", output=f"{expected}\n", rules=("R023",))


class MatchingQualification(Qualification):
    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():
            raise ValueError("built compiler and runtime are required")
        with tempfile.TemporaryDirectory(prefix="rava matching ") as name:
            self.root = Path(name)
            cases = matching_cases()
            for case in cases: self.source_test(case)
            rng = random.Random(self.seed)
            for index in range(self.generated): self.source_test(generated_case(rng, index))
            self.malformed_tests([case.source for case in cases if case.output is not None])
            tail = next(case for case in cases if case.name == "match_tail")
            source, executable = self.new_source(tail.source)
            built = self.invoke(["build", source, "-o", executable])
            problem = self.process_problem(built)
            processes = [built]
            if not problem:
                env = {key:value for key,value in self.environment.items() if not key.startswith("RAVA_")}
                env.update({"RAVA_MAX_FRAMES":"2", "RAVA_MAX_VALUES":"16"})
                ran = run_command([executable], environment=env, timeout=self.timeout)
                processes.append(ran)
                problem = self.process_problem(ran)
                if not problem and ran.stdout != "42\n": problem = "tail matching result differs"
            self.record("match_tail_bounded_frames", not problem, category="runtime", processes=processes, problem=problem, source=tail.source)
        report = self.write_report()
        report["generated_arithmetic_cases"] = 0
        report["generated_match_cases"] = self.generated
        self.report.write_text(json.dumps(report,indent=2,ensure_ascii=False)+"\n")
        return report


def main(arguments: Optional[Sequence[str]]=None)->int:
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler",type=Path,required=True)
    parser.add_argument("--runtime",type=Path,required=True)
    parser.add_argument("--report",type=Path,required=True)
    parser.add_argument("--generated",type=int,default=128)
    parser.add_argument("--malformed",type=int,default=512)
    parser.add_argument("--seed",type=int,default=SEED)
    parser.add_argument("--timeout",type=float,default=20)
    args=parser.parse_args(arguments)
    if args.generated<0 or args.malformed<0 or args.timeout<=0: parser.error("invalid campaign limits")
    qualifier=MatchingQualification(args.compiler,args.runtime,args.report,profile="m02-matching",timeout=args.timeout,
        seed=args.seed,generated=args.generated,malformed=args.malformed)
    try: report=qualifier.run()
    except (OSError, ValueError) as error:
        print(f"matching qualification: {error}",file=sys.stderr);return 2
    print(report["counts"])
    return 0 if report["success"] else 1


if __name__=="__main__": sys.exit(main())
