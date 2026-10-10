"""Registration, grammar and deterministic generator checks for M02 acceptance."""
from collections import Counter
import random
import unittest
from functional_acceptance import canonical_cases,functional_cases,generated_case,SEED
from functional_oracle import Reader
import check_spec

class FunctionalFixtures(unittest.TestCase):
    @classmethod
    def setUpClass(cls):cls.parser=check_spec.create_parser()

    def test_unique_case_names_and_exact_expected_result_category(self):
        cases=canonical_cases()+functional_cases()
        self.assertEqual(len(cases),len({c.name for c in cases}))
        for case in cases:
            self.assertNotEqual(case.output is None,case.diagnostic is None,case.name)
            self.assertTrue(case.rules)

    def test_every_source_is_canonical_syntax(self):
        for case in canonical_cases()+functional_cases():
            with self.subTest(name=case.name):check_spec.parse_source(self.parser,case.source.decode())

    def test_acceptance_sources_keep_original_examples(self):
        from functional_acceptance import ROOT
        examples=ROOT/'docs/spec/v0.1/examples'
        cases={c.name:c.source.decode() for c in canonical_cases()}
        self.assertEqual(cases['canonical_recursive_generic_tree'],(examples/'06-recursive-tree.rava').read_text())
        self.assertEqual(cases['canonical_higher_order_search'],(examples/'05-higher-order-search.rava').read_text())
        self.assertEqual(cases['canonical_closure_subject'],(examples/'13-closure-subject.rava').read_text())
        self.assertTrue(cases['canonical_outcome_pipeline_known'].startswith((examples/'02-outcome-pipeline.rava').read_text()))

    def test_generators_have_fixed_seeds_and_balanced_families(self):
        first,second=random.Random(SEED),random.Random(SEED)
        a=[generated_case(first,i) for i in range(128)];b=[generated_case(second,i) for i in range(128)]
        self.assertEqual(a,b)
        self.assertEqual(set(Counter(c.family for c in a).values()),{32})
        for case in a:check_spec.parse_source(self.parser,case.case.source.decode())

    def test_boundary_sources_and_scaled_oracle_results(self):
        from functional_boundaries import runtime_cases,type_budget_cases
        from functional_oracle import output,OracleLimit
        for case in runtime_cases(iterations=12):
            with self.subTest(name=case.name):
                check_spec.parse_source(self.parser,case.source)
                if case.exit_code==0:self.assertEqual(output(case.source),case.expected)
                else:
                    with self.assertRaises(OracleLimit):output(case.source,steps=1000)
        for name,source in type_budget_cases():
            with self.subTest(name=name):check_spec.parse_source(self.parser,source)

    def test_completion_interactions_are_registered(self):
        names={c.name for c in canonical_cases()+functional_cases()}
        for name in ['generic_unused_body_type_error','generic_local_reference_is_monomorphic','closure_nested_data_equality','foreach_skip_from_nested_repeat','propagation_respects_written_argument_order','outcome_unused_inside_closure','division_zero_outcome']:
            self.assertIn(name,names)

if __name__=='__main__':unittest.main()
