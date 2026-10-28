#!/usr/bin/env python3
"""Compile and execute Number programs against an independent Fraction oracle."""
from __future__ import annotations
import argparse
from fractions import Fraction
from pathlib import Path
import random
import sys
import tempfile
from typing import List, Optional, Sequence, Tuple
from native_qualification import Qualification, SourceCase, SEED, program, source_case, run_command


def shown_number(value: Fraction) -> str:
    """A Number as Rava shows it: its exact decimal when the expansion ends, else its fraction."""
    rest, twos, fives = value.denominator, 0, 0
    while rest % 2 == 0:
        rest, twos = rest // 2, twos + 1
    while rest % 5 == 0:
        rest, fives = rest // 5, fives + 1
    if rest != 1:
        return f"{value.numerator}/{value.denominator}"
    scale = max(twos, fives)
    digits = str(abs(value.numerator) * 2 ** (scale - twos) * 5 ** (scale - fives))
    sign = "-" if value < 0 else ""
    if scale == 0:
        return sign + digits
    digits = digits.rjust(scale + 1, "0")
    return f"{sign}{digits[:-scale]}.{digits[-scale:]}"


def output(value: Fraction) -> str:
    return shown_number(value) + "\n"


def number_expression(rng: random.Random, depth: int = 0) -> Tuple[str, Fraction]:
    if depth >= 3 or rng.randrange(3) == 0:
        numerator = rng.getrandbits(rng.choice([0, 8, 32, 64, 128]))
        scale = rng.randrange(0, 41)
        exponent = rng.randrange(-12, 13)
        denominator = 10**scale
        whole, fractional = divmod(numerator, denominator)
        literal = f"{whole}.{fractional:0{max(scale, 1)}d}e{exponent:+d}"
        value = Fraction(numerator, denominator)
        value *= Fraction(10**exponent, 1) if exponent >= 0 else Fraction(1, 10**(-exponent))
        if rng.randrange(3) == 0:
            literal = f"(-{literal})"
            value = -value
        return literal, value
    left, a = number_expression(rng, depth+1)
    right, b = number_expression(rng, depth+1)
    operator = rng.choice(["+", "-", "*", "plus", "minus", "times"])
    value = a+b if operator in ("+", "plus") else a-b if operator in ("-", "minus") else a*b
    return f"({left} {operator} {right})", value


def numeric_cases() -> List[SourceCase]:
    cases: List[SourceCase] = []
    values = [
        ("number_zero", "0.0", Fraction(0)),
        ("number_negative_zero", "-0.000e-80", Fraction(0)),
        ("number_one", "1.0", Fraction(1)),
        ("number_tenth", "0.1", Fraction(1, 10)),
        ("number_exact_sum", "0.1 plus 0.2", Fraction(3, 10)),
        ("number_contextual_return", "42", Fraction(42)),
        ("number_contextual_addition", "0.1 + 1", Fraction(11, 10)),
        ("number_exact_subtraction", "0.3 - 0.2", Fraction(1, 10)),
        ("number_exact_product", "0.1 * 0.2", Fraction(1, 50)),
        ("number_cancellation", "0.12345678901234567890123456789 - 0.12345678901234567890123456789", Fraction(0)),
        ("number_negative", "-123.456", Fraction(-15432, 125)),
        ("number_positive_sign", "+0.125", Fraction(1, 8)),
        ("number_digit_separators", "1_000.00_25", Fraction(400001, 400)),
        ("number_leading_zeroes", "00001.00000", Fraction(1)),
        ("number_positive_exponent", "0.1e+3", Fraction(100)),
        ("number_negative_exponent", "-0.3e-4", Fraction(-3, 100000)),
        ("number_large_exponent", "1.0e80", Fraction(10**80)),
        ("number_tiny", "1.0e-80", Fraction(1, 10**80)),
        ("number_large_times_tiny", "1.0e80 * 1.0e-80", Fraction(1)),
        ("number_trailing_zero_reduction", "123.450000000000", Fraction(2469, 20)),
        ("number_product_reduction", "0.125 * 8.0", Fraction(1)),
        ("number_precedence", "0.1 + 0.2 * 0.3", Fraction(4, 25)),
        ("number_parentheses", "(0.1 + 0.2) * 0.3", Fraction(9, 100)),
        ("number_left_associativity", "1.0 - 0.3 - 0.2", Fraction(1, 2)),
        ("number_explicit_conversion", "call as number(value: 42)", Fraction(42)),
        ("number_conversion_arithmetic", "call as number(value: -3) * 0.25", Fraction(-3, 4)),
        ("number_large_int_conversion", "call as number(value: 18446744073709551616) + 0.5", Fraction(2**65+1, 2)),
        ("number_conversion_after_int_arithmetic", "call as number(value: 3 * 7) + 0.125", Fraction(169, 8)),
    ]
    for name, expression, value in values:
        cases.append(source_case(name, program(expression, "Number"), profile="m02-numeric", output=output(value), rules=("R009", "R010")))
    comparisons = [
        ("number_decimal_identity", "0.1 + 0.2 is 0.3", "true\n"),
        ("number_contextual_comparison", "1.0 == 1", "true\n"),
        ("number_different_representations", "0.50 == 5.0e-1", "true\n"),
        ("number_negative_order", "-0.01 < 0.0", "true\n"),
        ("number_large_order", "123456789012345678901234567890.1 > 123456789012345678901234567890.0", "true\n"),
        ("number_tiny_order", "1.0e-80 < 2.0e-80", "true\n"),
        ("number_unequal", "0.3 is not 0.300000000000000000000001", "true\n"),
    ]
    for name, expression, expected in comparisons:
        cases.append(source_case(name, program(expression, "Bool"), profile="m02-numeric", output=expected, rules=("R009", "R010")))
    programs = [
        ("number_contextual_branch", program("when true then 0.1 otherwise 1", "Number"), Fraction(1, 10)),
        ("number_contextual_annotation", "def main() ret Number =\n  let value as Number be 42\n  return value\n", Fraction(42)),
        ("number_local", "def main() ret Number =\n  let value as Number be 0.1\n  return value + 0.2\n", Fraction(3, 10)),
        ("number_function_call", "def add(first left of Number, second right of Number) ret Number =\n  return left + right\n"+program("call add(second: 0.2, first: 0.1)", "Number"), Fraction(3, 10)),
        ("number_subject", "def twice(value of Number) ret Number =\n  return it * 2.0\n"+program("call twice(value: 0.15)", "Number"), Fraction(3, 10)),
        ("number_conditional_return", program("when true then 0.1 otherwise 0.2", "Number"), Fraction(1, 10)),
        ("number_phi", "def main() ret Number =\n  let value be when false then 0.1 otherwise 0.2\n  return value + 0.1\n", Fraction(3, 10)),
        ("number_tail_accumulation", "def add tenths(remaining of Int, total of Number) ret Number =\n  return when remaining == 0 then total otherwise (call add tenths(remaining: remaining - 1, total: total + 0.1))\n"+program("call add tenths(remaining: 10000, total: 0.0)", "Number"), Fraction(1000)),
        ("number_mixed_parameter_kinds", "def choose(amount of Number, enabled of Bool, offset of Int) ret Number =\n  return when enabled then (amount + call as number(value: offset)) otherwise amount\n"+program("call choose(enabled: true, offset: 2, amount: 0.5)", "Number"), Fraction(5, 2)),
        ("number_ancestor_borrow", "def identity(value of Number) ret Number =\n  return it\ndef main() ret Number =\n  let original be 0.125\n  let borrowed be call identity(value: original)\n  return original + borrowed\n", Fraction(1, 4)),
    ]
    for name, source, value in programs:
        cases.append(source_case(name, source, profile="m02-numeric", output=output(value), rules=("R015", "R016", "R019", "R022")))
    negative = [
        ("number_return_under_int", program("42.0"), "E_TYPE"),
        ("integer_return_under_number", "def main() ret Number =\n  let value be 42\n  return value\n", "E_TYPE"),
        ("number_no_mixed_addition", "def main() ret Number =\n  let value be 1\n  return 0.1 + value\n", "E_TYPE"),
        ("number_no_mixed_comparison", "def main() ret Bool =\n  let value be 1\n  return 1.0 == value\n", "E_TYPE"),
        ("number_no_truthiness", program("when 0.1 then 1 otherwise 0"), "E_TYPE"),
        ("number_branch_mismatch", "def main() ret Number =\n  let value be 1\n  return when true then 0.1 otherwise value\n", "E_TYPE"),
        ("number_annotation_mismatch", "def main() ret Number =\n  let integer be 42\n  let value as Number be integer\n  return value\n", "E_TYPE"),
        ("number_conversion_bool", program("call as number(value: true)", "Number"), "E_TYPE"),
        ("number_conversion_number", program("call as number(value: 1.0)", "Number"), "E_TYPE"),
        ("number_conversion_label", program("call as number(for: 1)", "Number"), "E_LABEL"),
        ("number_conversion_missing", program("call as number()", "Number"), "E_LABEL"),
        ("number_conversion_duplicate", program("call as number(value: 1, value: 2)", "Number"), "E_LABEL"),
        ("number_integer_exponent_spelling", program("1e3", "Number"), "E_PARSE"),
        ("number_leading_dot", program(".1", "Number"), "E_PARSE"),
        ("number_trailing_dot", program("1.", "Number"), "E_PARSE"),
        ("number_missing_exponent", program("1.0e+", "Number"), "E_PARSE"),
        ("number_exponent_separator", program("1.0e1_0", "Number"), "E_PARSE"),
        ("number_exponent_limit", program("1.0e4097", "Number"), "E_LIMIT"),
        ("number_negative_exponent_limit", program("1.0e-4097", "Number"), "E_LIMIT"),
        ("number_prelude_redefinition", "def as number(value of Int) ret Number =\n  return 0.0\n"+program("call as number(value: 42)", "Number"), "E_SCOPE"),
    ]
    for name, source, diagnostic in negative:
        cases.append(source_case(name, source, profile="m02-numeric", diagnostic=diagnostic, rules=("R009", "R010", "R015", "R016")))
    return cases


class NumericQualification(Qualification):
    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():
            raise ValueError("compiler executable and runtime archive are required")
        with tempfile.TemporaryDirectory(prefix="rava numeric ") as directory:
            self.root = Path(directory)
            for case in numeric_cases():
                self.source_test(case)
            rng = random.Random(self.seed)
            for i in range(self.generated):
                expression, value = number_expression(rng)
                self.source_test(source_case(f"generated_number_{i:04}", program(expression, "Number"),
                                            profile="m02-numeric", output=output(value), rules=("R009", "R010")))
        return self.write_report()


def main(arguments: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, required=True)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--generated", type=int, default=64)
    parser.add_argument("--seed", type=int, default=SEED)
    parser.add_argument("--timeout", type=float, default=20)
    args = parser.parse_args(arguments)
    if args.generated < 0 or args.timeout <= 0:
        parser.error("case count must be non-negative and timeout positive")
    q = NumericQualification(args.compiler, args.runtime, args.report, profile="m02-numeric", timeout=args.timeout,
                             seed=args.seed, generated=args.generated, malformed=0)
    try:
        report = q.run()
    except (OSError, ValueError) as error:
        print(f"numeric qualification: {error}", file=sys.stderr)
        return 2
    print(report["counts"])
    return 0 if report["success"] else 1


if __name__ == "__main__":
    sys.exit(main())
