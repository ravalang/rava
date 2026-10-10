#!/usr/bin/env python3
"""Native String and pipeline qualification with deterministic source generators."""
from __future__ import annotations
import argparse
from pathlib import Path
import random
import sys
import tempfile
from typing import List, Optional, Sequence, Tuple
from native_qualification import Qualification, SourceCase, SEED, program, source_case


def literal(value: str, escaped_unicode: bool = False) -> str:
    pieces = []
    escapes = {'"': '\\"', '\\': '\\\\', '\n': '\\n', '\r': '\\r', '\t': '\\t'}
    for char in value:
        codepoint = ord(char)
        if 0xD800 <= codepoint <= 0xDFFF:
            raise ValueError("String literals require Unicode scalar values")
        if char in escapes:
            pieces.append(escapes[char])
        elif codepoint < 32 or (escaped_unicode and codepoint >= 127):
            pieces.append(f"\\u{{{codepoint:x}}}")
        else:
            pieces.append(char)
    return '"' + ''.join(pieces) + '"'


def string_expression(rng: random.Random, depth: int = 0) -> Tuple[str, str]:
    if depth >= 3 or rng.randrange(3) == 0:
        alphabet = ['a', 'Z', ' ', '0', 'é', '中', '🙂', '\u0301', '\n', '\t', '\x00', '\\', '"', '$', '{', '}', '\U0010ffff']
        value = ''.join(rng.choice(alphabet) for _ in range(rng.randrange(0, 24)))
        return literal(value, bool(rng.randrange(2))), value
    left, a = string_expression(rng, depth + 1)
    right, b = string_expression(rng, depth + 1)
    source = f"call concatenate(left: {left}, right: {right})" if rng.randrange(2) else f"call concatenate(right: {right}, left: {left})"
    return source, a + b


def value_cases() -> List[SourceCase]:
    cases: List[SourceCase] = []
    def add(name: str, source: str, expected: str, *rules: str) -> None:
        cases.append(source_case(name, source, profile="m02-values", output=expected, rules=rules or ("R012", "R029")))
    strings = [
        ("empty", ""), ("ascii", "Hello, Rava"), ("portuguese", "ação — Luanda"),
        ("cjk", "漢字 中文"), ("astral", "🙂🚀"), ("combining", "e\u0301"),
        ("unicode_boundaries", "\x00\x7f\x80\u07ff\u0800\ud7ff\ue000\uffff\U00010000\U0010ffff"),
        ("quoted", '\\ " \\n \\u{41}'), ("newlines", "one\ntwo\rthree\tfour"),
        ("interpolation_content", "${value} $$ # comment"), ("triple_quotes", '"""'),
        ("bidi_content", "start\u202eend\u202c"),
    ]
    for name, text in strings:
        add("string_"+name, program(literal(text), "String"), text+"\n", "R012")
        add("string_escaped_"+name, program(literal(text, True), "String"), text+"\n", "R012")
    for name, expression, expected in [
        ("string_concat", 'call concatenate(left: "Hello, ", right: "Rava")', "Hello, Rava\n"),
        ("string_reordered_labels", 'call concatenate(right: "right", left: "left")', "leftright\n"),
        ("string_empty_left", 'call concatenate(left: "", right: "🙂")', "🙂\n"),
        ("string_empty_right", 'call concatenate(left: "é", right: "")', "é\n"),
        ("string_empty_both", 'call concatenate(left: "", right: "")', "\n"),
    ]:
        add(name, program(expression, "String"), expected)
    for name, expression, expected in [
        ("equal_scalar_values", '"é" is "\\u{e9}"', "true\n"),
        ("distinct_normalizations", '"é" is "e\\u{301}"', "false\n"),
        ("unicode_scalar_order", '"\\u{e000}" < "\\u{10000}"', "true\n"),
        ("string_prefix_order", '"a" < "aa"', "true\n"),
        ("empty_string_order", '"" < "a"', "true\n"),
        ("embedded_nul_order", '"a\\u{0}" < "aa"', "true\n"),
        ("string_not_equal", '"abc" != "abd"', "true\n"),
    ]:
        add(name, program(expression, "Bool"), expected, "R012", "R015")
    add("string_phi", 'def main() ret String =\n  let result be when false then "left" otherwise "right"\n  return call concatenate(left: result, right: "!")\n', "right!\n")
    add("string_function", 'def greeting(for name of String) ret String =\n  return call concatenate(left: "Hello, ", right: it)\n'+program('call greeting(for: "Lina")', "String"), "Hello, Lina\n")
    add("string_ancestor_lifetime", 'def identity(value of String) ret String =\n  return value\ndef main() ret String =\n  let original be "🙂"\n  let returned be call identity(value: original)\n  return call concatenate(left: original, right: returned)\n', "🙂🙂\n")
    add("string_tail_transfer", 'def retain(remaining of Int, value of String) ret String =\n  return when remaining == 0 then value otherwise (call retain(remaining: remaining - 1, value: value))\n'+program('call retain(value: "Rava🙂", remaining: 100000)', "String"), "Rava🙂\n")
    add("string_tail_concat", 'def repeat(remaining of Int, value of String) ret String =\n  return when remaining == 0 then value otherwise (call repeat(remaining: remaining - 1, value: call concatenate(left: value, right: "x")))\n'+program('call repeat(value: "", remaining: 1000)', "String"), "x"*1000+"\n")
    pipelines = [
        ("pipeline_no_stages", "def main() ret Int =\n  return take 42\n    yield it\n", "42\n"),
        ("pipeline_arithmetic", "def main() ret Int =\n  let result be take 6\n    then it * 7\n    yield it\n  return result\n", "42\n"),
        ("pipeline_number_conversion", "def main() ret Number =\n  return take 3\n    then call as number(value: it)\n    then it * 0.1\n    yield it\n", "3/10\n"),
        ("pipeline_boolean_transition", "def main() ret Bool =\n  return take 42\n    then it >= 10\n    then not it\n    yield it\n", "false\n"),
        ("pipeline_string_transition", 'def main() ret String =\n  return take true\n    then when it then "yes" otherwise "no"\n    then call concatenate(left: it, right: "!")\n    yield it\n', "yes!\n"),
        ("pipeline_nested_stage", "def main() ret Int =\n  return take 10\n    then take 20\n      then it + 1\n      yield it\n    then it * 2\n    yield it\n", "42\n"),
        ("pipeline_nested_final_yield", "def main() ret Int =\n  return take 20\n    yield take it\n      then it + 1\n      yield it * 2\n", "42\n"),
        ("pipeline_restores_subject", "def transform(value of Int) ret Int =\n  let result be take 10\n    then it * 2\n    yield it\n  return result + it\n"+program("call transform(value: 22)"), "42\n"),
        ("pipeline_initial_uses_outer_subject", "def transform(value of Int) ret Int =\n  return take it\n    then it + 1\n    yield it\n"+program("call transform(value: 41)"), "42\n"),
        ("pipeline_multiple_parameter_function", "def transform(left of Int, right of Int) ret Int =\n  return take left\n    then it + right\n    yield it\n"+program("call transform(right: 7, left: 35)"), "42\n"),
        ("pipeline_retains_named_outer", "def main() ret Int =\n  let offset be 2\n  return take 20\n    then it * 2\n    yield it + offset\n", "42\n"),
        ("pipeline_unit_perform", "def main() ret Int =\n  perform take ()\n    then ()\n    yield it\n  return 42\n", "42\n"),
        ("pipeline_final_tail_call", "def countdown(value of Int) ret Int =\n  return take value\n    yield when it <= 0 then 42 otherwise (call countdown(value: it - 1))\n"+program("call countdown(value: 100000)"), "42\n"),
    ]
    for name, source, expected in pipelines:
        add(name, source, expected, "R018", "R029", "R030")
    negatives = [
        ("string_plus_requires_numeric", program('"a" + "b"', "String"), "E_TYPE"),
        ("string_under_int", program('"42"'), "E_TYPE"),
        ("integer_under_string", program('42', "String"), "E_TYPE"),
        ("string_negation", program('-"a"', "String"), "E_TYPE"),
        ("string_condition", program('when "" then 1 otherwise 0'), "E_TYPE"),
        ("string_concat_wrong_type", program('call concatenate(left: 1, right: "a")', "String"), "E_TYPE"),
        ("string_concat_missing_label", program('call concatenate(left: "a")', "String"), "E_LABEL"),
        ("string_concat_unknown_label", program('call concatenate(left: "a", extra: "b")', "String"), "E_LABEL"),
        ("string_concat_duplicate_label", program('call concatenate(left: "a", left: "b")', "String"), "E_LABEL"),
        ("string_mixed_comparison", program('"42" == 42', "Bool"), "E_TYPE"),
        ("string_unknown_escape", program('"\\a"', "String"), "E_PARSE"),
        ("string_json_unicode_escape", program('"\\u0041"', "String"), "E_PARSE"),
        ("string_surrogate_escape", program('"\\u{d800}"', "String"), "E_PARSE"),
        ("string_out_of_range_escape", program('"\\u{110000}"', "String"), "E_PARSE"),
        ("string_empty_escape", program('"\\u{}"', "String"), "E_PARSE"),
        ("string_seven_digit_escape", program('"\\u{0000041}"', "String"), "E_PARSE"),
        ("string_literal_newline", program('"a\nb"', "String"), "E_PARSE"),
        ("string_literal_cr", program('"a\rb"', "String"), "E_PARSE"),
        ("pipeline_missing_yield", "def main() ret Int =\n  return take 1\n    then it + 1\n", "E_PARSE"),
        ("pipeline_argument_label", "def twice(value of Int) ret Int =\n  return it * 2\ndef main() ret Int =\n  return take 21\n    then call twice()\n    yield it\n", "E_LABEL"),
        ("pipeline_current_type", "def main() ret Int =\n  return take 1\n    then true\n    then it + 1\n    yield it\n", "E_TYPE"),
        ("pipeline_subject_does_not_escape", "def main() ret Int =\n  let result be take 42\n    yield it\n  return it\n", "E_SUBJECT"),
        ("pipeline_perform_keeps_value_type", "def main() ret Int =\n  perform take 42\n    yield it\n  return 42\n", "E_TYPE"),
        ("string_prelude_name", 'def concatenate(left of String, right of String) ret String =\n  return left\n'+program('"test"', "String"), "E_SCOPE"),
    ]
    for name, source, diagnostic in negatives:
        cases.append(source_case(name, source, profile="m02-values", diagnostic=diagnostic, rules=("R012", "R029", "R030")))
    return cases


class ValueQualification(Qualification):
    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():
            raise ValueError("compiler executable and runtime archive are required")
        with tempfile.TemporaryDirectory(prefix="rava values ") as directory:
            self.root=Path(directory)
            for case in value_cases():
                self.source_test(case)
            rng=random.Random(self.seed)
            for i in range(self.generated):
                expression,value=string_expression(rng)
                self.source_test(source_case(f"generated_string_{i:04}",program(expression,"String"),
                                            profile="m02-values",output=value+"\n",rules=("R012",)))
            if self.malformed:
                self.malformed_tests([case.source for case in value_cases() if case.output is not None])
        return self.write_report()


def main(arguments: Optional[Sequence[str]]=None)->int:
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler",type=Path,required=True)
    parser.add_argument("--runtime",type=Path,required=True)
    parser.add_argument("--report",type=Path,required=True)
    parser.add_argument("--generated",type=int,default=64)
    parser.add_argument("--malformed",type=int,default=256)
    parser.add_argument("--seed",type=int,default=SEED)
    parser.add_argument("--timeout",type=float,default=20)
    args=parser.parse_args(arguments)
    if args.generated<0 or args.malformed<0 or args.timeout<=0:
        parser.error("case count must be non-negative and timeout positive")
    q=ValueQualification(args.compiler,args.runtime,args.report,profile="m02-values",timeout=args.timeout,
                         seed=args.seed,generated=args.generated,malformed=args.malformed)
    try:
        report=q.run()
    except (OSError,ValueError) as error:
        print(f"value qualification: {error}",file=sys.stderr);return 2
    print(report["counts"])
    return 0 if report["success"] else 1


if __name__=="__main__":
    sys.exit(main())
