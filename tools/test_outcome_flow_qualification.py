"""Canonical syntax and reference expectations for outcome-flow regressions."""
import unittest
from functional_oracle import output
import check_spec
from outcome_flow_qualification import cases

class OutcomeFlowFixtures(unittest.TestCase):
    def test_unique_and_complete_expectations(self):
        items=cases();self.assertEqual(len(items),len({c.name for c in items}))
        self.assertGreaterEqual(len(items),30)
        for c in items:self.assertNotEqual(c.output is None,c.diagnostic is None,c.name)
    def test_all_cases_use_canonical_syntax(self):
        parser=check_spec.create_parser()
        for c in cases():
            with self.subTest(name=c.name):check_spec.parse_source(parser,c.source.decode())
    def test_positive_values_match_independent_execution(self):
        for c in cases():
            if c.output is not None:
                with self.subTest(name=c.name):self.assertEqual(output(c.source.decode()),c.output)

if __name__=='__main__':unittest.main()
