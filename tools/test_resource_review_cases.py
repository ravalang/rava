"""Keep independent source fixtures grammatical and expectations reproducible."""
import unittest
from functional_oracle import check_spec
from resource_review_cases import fixed_cases, temporal_cases, rounding_cases, calendar_cases, calendar_nanosecond_cases

class ResourceSourceCaseTests(unittest.TestCase):
    def test_all_positive_source_follows_canonical_grammar(self):
        parser=check_spec.create_parser()
        for case in list(fixed_cases())+list(temporal_cases(count=16))+list(rounding_cases(count=32))+list(calendar_cases())+list(calendar_nanosecond_cases()):
            with self.subTest(case=case.name):
                check_spec.parse_source(parser,case.source)

    def test_unique_case_names_and_single_expectation(self):
        cases=list(fixed_cases())+list(temporal_cases())+list(rounding_cases())+list(calendar_cases())+list(calendar_nanosecond_cases())
        self.assertEqual(len(cases),len({c.name for c in cases}))
        for case in cases:
            self.assertNotEqual(case.output is None,case.diagnostic is None,case.name)
            self.assertTrue(case.rules,case.name)

    def test_seeded_generators_are_repeatable(self):
        self.assertEqual(list(temporal_cases(57,16)),list(temporal_cases(57,16)))
        self.assertEqual(list(rounding_cases(59,16)),list(rounding_cases(59,16)))
        self.assertNotEqual(list(rounding_cases(59,16)),list(rounding_cases(60,16)))

if __name__=='__main__':unittest.main()
