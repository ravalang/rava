"""Canonical syntax and independent countdown results for repeat tests."""
from pathlib import Path
import random
import sys
import unittest
from repeat_control_qualification import SEED,repeat_cases,generated_repeat

class RepeatFixtures(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0,str(Path(__file__).resolve().parent.parent/'docs/spec/v0.1/tools'))
        import check_spec
        cls.reference=check_spec;cls.parser=check_spec.create_parser()

    def test_names_and_expected_outcomes(self):
        cases=repeat_cases();self.assertEqual(len(cases),len({case.name for case in cases}))
        for case in cases:self.assertNotEqual(case.output is None,case.diagnostic is None)

    def test_canonical_repeat_syntax(self):
        for case in repeat_cases():
            with self.subTest(case=case.name):self.reference.parse_source(self.parser,case.source.decode())

    def test_countdown_closed_form_against_iteration(self):
        rng=random.Random(SEED)
        for i in range(1024):
            result=generated_repeat(rng,i);self.assertEqual(result.case.output,f'{result.expected()}\n')
            if i<128:self.reference.parse_source(self.parser,result.case.source.decode())

if __name__=='__main__':unittest.main()
