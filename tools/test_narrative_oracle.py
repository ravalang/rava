"""Independent execution, evaluation-order and collection model checks."""
from fractions import Fraction
import random
import unittest
from control_qualification import function
from functional_oracle import (ListValue, PairValue, RecordValue, VariantValue,
    FunctionValue, OracleError, OracleLimit, structural_equal)
from narrative_oracle import (SetValue, DictionaryValue, dictionary, unique,
    Machine, Reader, run_source, output)
from narrative_cases import all_cases, query, BOOL
from narrative_generated import generated_case
from narrative_boundaries import runtime_cases


class NarrativeOracleTests(unittest.TestCase):
    def test_all_fixed_program_outputs(self):
        for case in all_cases():
            if case.output is not None:
                with self.subTest(name=case.name):
                    self.assertEqual(output(case.source.decode()),case.output)

    def test_generated_programs_agree_with_direct_models(self):
        rng=random.Random(90123)
        families=set()
        for index in range(84):
            case,family=generated_case(rng,index);families.add(family)
            with self.subTest(name=case.name):
                self.assertEqual(output(case.source.decode()),case.output)
        self.assertEqual(families,{'query','percentage','group','join','left_join','sets','dictionary','assessment'})

    def test_runtime_boundaries_match_explicit_oracle_budget(self):
        for case in runtime_cases():
            with self.subTest(name=case.name):
                if case.code==0:
                    self.assertEqual(output(case.source,steps=20000),case.output)
                else:
                    with self.assertRaises(OracleLimit):
                        output(case.source,steps=20000)

    def test_filter_sort_and_map_each_evaluate_once(self):
        source=function('return '+query('[3,1,0,2]','item','keep those where item > 0','then sort by item ascending','then transform each to item * 2 as answer'),'List of Int')
        value,machine=run_source(source)
        self.assertEqual(list(value.items()),[2,4,6])
        self.assertEqual(machine.callback_evaluations,4+3+3)

    def test_sort_equal_keys_is_stable_in_both_directions(self):
        for descending in [False,True]:
            source=function('return '+query('[(1,0),(1,1),(1,2)]','row','then sort by row.left '+('descending' if descending else 'ascending'),'then transform each to row.right as index'),'List of Int')
            self.assertEqual(output(source),'[0, 1, 2]\n')

    def test_group_projection_runs_once_for_each_row(self):
        source=function('return '+query('[1,2,1,3]','item','then group by item as group','then transform each to call size(of: group.items) as size'),'List of Nat')
        value,machine=run_source(source)
        self.assertEqual([item.value for item in value.items()],[2,1,1])
        self.assertEqual(machine.callback_evaluations,7)

    def test_join_predicate_runs_for_every_pair(self):
        source=function('return '+query('[1,2,1]','left','then join with [1,3] as right on left is right into pair'),'List of (Pair of Int and Int)')
        value,machine=run_source(source)
        self.assertEqual(len(value),2)
        self.assertEqual(machine.callback_evaluations,6)

    def test_set_quantifier_visits_all_distinct_elements(self):
        source=function('return any (a set of Int with [1,1,2,3]) as item satisfy item > 0','Bool')
        value,machine=run_source(source)
        self.assertTrue(value)
        self.assertEqual(machine.callback_evaluations,3)

    def test_list_quantifier_short_circuits(self):
        source=function('return any [1,2,3] as item satisfy item > 0','Bool')
        value,machine=run_source(source)
        self.assertTrue(value)
        self.assertEqual(machine.callback_evaluations,1)

    def test_counted_quantifier_visits_every_element(self):
        source=function('return at least 0 of [1,2,3] as item satisfy item > 0','Bool')
        value,machine=run_source(source)
        self.assertTrue(value)
        self.assertEqual(machine.callback_evaluations,3)

    def test_nested_set_and_dictionary_equality_is_structural(self):
        first=unique([1,2,1]);second=unique([2,1])
        self.assertTrue(structural_equal(first,second))
        a=dictionary([PairValue(first,ListValue((1,2)))])
        b=dictionary([PairValue(second,ListValue((1,2)))])
        self.assertTrue(structural_equal(a,b))
        self.assertEqual(len(unique([a,b])),1)
        self.assertFalse(structural_equal(a,dictionary([PairValue(second,ListValue((2,1)))])))

    def test_dictionary_duplicate_policies(self):
        entries=[PairValue(1,'first'),PairValue(2,'other'),PairValue(1,'last')]
        result=dictionary(entries)
        self.assertEqual(result.entries,(PairValue(1,'last'),PairValue(2,'other')))
        checked=dictionary(entries,checked=True)
        self.assertEqual(checked.case,'imperfect')
        self.assertEqual(checked.payload.fields,(('key',1),))

    def test_function_equality_stays_disabled_inside_carriers(self):
        function_value=FunctionValue('test',(),())
        with self.assertRaises(OracleError):
            structural_equal(SetValue((function_value,)),SetValue((function_value,)))
        with self.assertRaises(OracleError):
            structural_equal(DictionaryValue((PairValue(1,function_value),)),DictionaryValue((PairValue(1,function_value),)))

    def test_query_output_item_budget(self):
        source=function('return '+query('[1,2,3]','left','then join with [1,2,3] as right on true into pair'),'List of (Pair of Int and Int)')
        with self.assertRaises(OracleLimit):run_source(source,items=5)

    def test_rule_recursion_uses_explicit_frame_budget(self):
        source='rule recursive for Int =\n  it satisfies recursive\n'+function('return 1 satisfies recursive','Bool')
        with self.assertRaises(OracleLimit):output(source,frames=4)

    def test_m02_canonical_examples_keep_their_results(self):
        from functional_acceptance import canonical_cases
        for case in canonical_cases():
            with self.subTest(name=case.name):self.assertEqual(output(case.source.decode()),case.output)


if __name__=='__main__':unittest.main()
