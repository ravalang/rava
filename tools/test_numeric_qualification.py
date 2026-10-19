"""Check numeric source fixtures and independent exact arithmetic expectations."""
import ast
from decimal import Decimal
from fractions import Fraction
import random
import sys
from pathlib import Path
import unittest
from numeric_qualification import SEED, number_expression, numeric_cases, output


def evaluate(node, text):
    if isinstance(node, ast.Expression):
        return evaluate(node.body, text)
    if isinstance(node, ast.Constant):
        return Fraction(Decimal(ast.get_source_segment(text, node)))
    if isinstance(node, ast.UnaryOp):
        value = evaluate(node.operand, text)
        return -value if isinstance(node.op, ast.USub) else value
    if isinstance(node, ast.BinOp):
        left, right = evaluate(node.left, text), evaluate(node.right, text)
        if isinstance(node.op, ast.Add):
            return left+right
        if isinstance(node.op, ast.Sub):
            return left-right
        return left*right
    raise AssertionError(type(node))


class NumericOracleTests(unittest.TestCase):
    def test_number_generator_against_decimal_parser_and_ast(self):
        rng = random.Random(SEED)
        for _ in range(1024):
            source, expected = number_expression(rng)
            text = source.replace(" plus ", " + ").replace(" minus ", " - ").replace(" times ", " * ")
            self.assertEqual(evaluate(ast.parse(text, mode="eval"), text), expected)

    def test_profile_case_names_and_rendering(self):
        cases = numeric_cases()
        self.assertEqual(len(cases), len({case.name for case in cases}))
        self.assertEqual(output(Fraction(3, 10)), "0.3\n")
        self.assertEqual(output(Fraction(1, 3)), "1/3\n")
        self.assertEqual(output(Fraction(1, 1048576)), "0.00000095367431640625\n")
        self.assertEqual(output(Fraction(42)), "42\n")
        self.assertEqual(output(Fraction(0)), "0\n")
        self.assertTrue(all(case.profile == "m02-numeric" for case in cases))

    def test_numeric_syntax_fixtures(self):
        root = Path(__file__).resolve().parent.parent
        sys.path.insert(0, str(root / "docs/spec/v0.1/tools"))
        import check_spec
        parser = check_spec.create_parser()
        for case in numeric_cases():
            with self.subTest(case=case.name):
                if case.diagnostic == "E_PARSE":
                    with self.assertRaises((check_spec.gp.UnexpectedInput, check_spec.gp.DedentError, check_spec.LexicalError)):
                        check_spec.parse_source(parser, case.source.decode())
                else:
                    check_spec.parse_source(parser, case.source.decode())


if __name__ == "__main__":
    unittest.main()
