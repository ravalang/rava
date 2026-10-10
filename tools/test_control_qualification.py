"""Validate native block-control fixtures and their independent branch oracle."""
import random
import re
from decimal import Decimal
from fractions import Fraction
import sys
import unittest
from pathlib import Path
from control_qualification import SEED, control_cases, generated_match, function, match, span_cases


def tree_literal(node):
    if hasattr(node, "type"):
        raw = str(node)
        if node.type == "INT":
            raw = raw.replace("_", "")
            return "Int", int(raw, 16 if raw.startswith("0x") else 10)
        if node.type == "NUMBER": return "Number", Fraction(Decimal(raw.replace("_", "")))
        if node.type == "STRING":
            escapes = {"n": "\n", "r": "\r", "t": "\t", "\\": "\\", '"': '"'}
            content = re.sub(r'\\(?:u\{([0-9a-fA-F]+)\}|([nrt"\\]))', lambda m: chr(int(m.group(1), 16)) if m.group(1) else escapes[m.group(2)], raw[1:-1])
            return "String", content
        raise AssertionError("unexpected token " + node.type)
    if node.data in ("negative_integer_pattern", "negate"):
        kind, value = tree_literal(node.children[0]); return kind, -value
    if node.data == "true": return "Bool", True
    if node.data == "false": return "Bool", False
    raise AssertionError("unexpected tree " + str(node.data))


def evaluate_generated_tree(tree):
    block = next(tree.find_data("match_block"))
    subject = tree_literal(block.children[0])
    for arm in block.children[1:]:
        if arm.data == "otherwise_arm":
            return tree_literal(arm.children[0].children[0].children[0])[1]
        pattern = tree_literal(arm.children[0])
        guard = len(arm.children) == 2 or tree_literal(arm.children[1]) == ("Bool", True)
        if subject == pattern and guard:
            return tree_literal(arm.children[-1].children[0].children[0])[1]
    raise AssertionError("generated match lacks a fallback")


class ControlFixtureTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0, str(Path(__file__).resolve().parent.parent / 'docs/spec/v0.1/tools'))
        import check_spec
        cls.reference = check_spec
        cls.parser = check_spec.create_parser()

    def test_fixture_names_and_contracts(self):
        cases = control_cases()
        self.assertEqual(len(cases), len({c.name for c in cases}))
        for case in cases:
            self.assertNotEqual(case.output is None, case.diagnostic is None, case.name)
            self.assertTrue(case.rules)

    def test_fixtures_follow_canonical_grammar(self):
        errors = (self.reference.gp.UnexpectedInput, self.reference.gp.DedentError, self.reference.LexicalError)
        for case in control_cases():
            with self.subTest(case=case.name):
                if case.diagnostic == "E_PARSE":
                    with self.assertRaises(errors): self.reference.parse_source(self.parser, case.source.decode())
                else: self.reference.parse_source(self.parser, case.source.decode())

    def test_diagnostic_span_fixtures_follow_the_grammar(self):
        for name, text, code, token in span_cases():
            with self.subTest(name=name):
                self.assertIn(token, text.encode())
                self.reference.parse_source(self.parser, text)
                self.assertTrue(code.startswith("E_"))

    def test_generated_expected_values(self):
        rng = random.Random(SEED)
        for i in range(1024):
            generated = generated_match(rng, i)
            self.assertEqual(generated.case.output, f"{generated.expected()}\n")
            tree = self.reference.parse_source(self.parser, generated.case.source.decode())
            self.assertEqual(evaluate_generated_tree(tree), generated.expected())

    def test_generated_cases_are_reproducible(self):
        a, b = random.Random(SEED), random.Random(SEED)
        self.assertEqual([generated_match(a, i) for i in range(100)], [generated_match(b, i) for i in range(100)])

    def test_whitespace_helpers_preserve_nested_blocks(self):
        text = function("return " + match("true", [("is true", "yield 42"), ("is false", "yield 0")]))
        self.assertIn("\n    is true then\n      yield 42\n", text)


if __name__ == '__main__': unittest.main()
