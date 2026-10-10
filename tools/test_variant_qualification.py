"""Validate variant fixtures against the canonical grammar and a source oracle."""
from pathlib import Path
import random
import re
import sys
import unittest
from variant_qualification import SEED, generated_variant, variant_cases


def source_result(source):
    entry = re.search(r'return call evaluate\(value: (First with (-?\d+)|Second with (-?\d+)|Idle)\)', source)
    if not entry:
        raise ValueError('missing generated entry')
    selected = entry.group(1).split()[0]
    value = int(entry.group(2) or entry.group(3) or 0)
    arms = dict(re.findall(r'is (First|Second|Idle)(?: with payload)? then\n      yield ([^\n]+)', source))
    expression = arms[selected]
    arithmetic = re.fullmatch(r'payload \* \((-?\d+)\) ([+-]) (\d+)', expression)
    if arithmetic:
        product = value * int(arithmetic.group(1))
        offset = int(arithmetic.group(3))
        return product + offset if arithmetic.group(2) == '+' else product - offset
    return int(expression)


class VariantFixtures(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0, str(Path(__file__).resolve().parent.parent/'docs/spec/v0.1/tools'))
        import check_spec
        cls.reference = check_spec
        cls.parser = check_spec.create_parser()

    def test_source_cases_have_unique_names_and_expected_results(self):
        cases = variant_cases()
        self.assertEqual(len(cases), len({c.name for c in cases}))
        for case in cases:
            self.assertNotEqual(case.output is None, case.diagnostic is None)
            self.assertTrue(case.rules)

    def test_canonical_grammar_matches_fixture_expectations(self):
        errors = (self.reference.gp.UnexpectedInput, self.reference.gp.DedentError, self.reference.LexicalError)
        for case in variant_cases():
            with self.subTest(name=case.name):
                if case.diagnostic == 'E_PARSE':
                    with self.assertRaises(errors):
                        self.reference.parse_source(self.parser, case.source.decode())
                else:
                    self.reference.parse_source(self.parser, case.source.decode())

    def test_generated_sources_agree_with_independent_oracle(self):
        rng = random.Random(SEED)
        for index in range(1024):
            generated = generated_variant(rng, index)
            text = generated.case.source.decode()
            self.reference.parse_source(self.parser, text)
            self.assertEqual(source_result(text), generated.expected())
            self.assertEqual(generated.case.output, f'{source_result(text)}\n')

    def test_generation_is_reproducible(self):
        a, b = random.Random(SEED), random.Random(SEED)
        self.assertEqual([generated_variant(a, i) for i in range(100)], [generated_variant(b, i) for i in range(100)])

    def test_oracle_reads_source_operator_and_payload(self):
        rng = random.Random(SEED)
        generated = next(value for value in (generated_variant(rng,i) for i in range(100)) if value.selected == 0)
        text = generated.case.source.decode()
        self.assertEqual(source_result(text.replace(' + 3', ' - 3')), source_result(text)-6)
        self.assertNotEqual(source_result(text.replace(' + 3', ' + 999')), generated.expected())

if __name__ == '__main__':
    unittest.main()
