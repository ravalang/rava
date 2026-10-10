"""Source-derived semantic tests for the independent continuation evaluator."""
from fractions import Fraction
from pathlib import Path
import random
import unittest
from functional_oracle import (
    ListValue, OracleError, OracleLimit, PairValue, RecordValue, VariantValue,
    decode_string, output, perfect, present, render, run_source, structural_equal,
)
from functional_acceptance import canonical_cases,functional_cases,generated_case,SEED
from option_outcome_qualification import builtin_cases
from control_qualification import function,match
from record_graph_qualification import repeat

class CanonicalExecution(unittest.TestCase):
    def test_grouped_expressions_preserve_precedence_and_exact_values(self):
        for expression, expected, result in [
            ('(1 + 2) * 3', '9\n', 'Int'),
            ('1 + (2 * 3)', '7\n', 'Int'),
            ('(10 - 3) - 2', '5\n', 'Int'),
            ('10 - (3 - 2)', '9\n', 'Int'),
            ('(0.1 + 0.2) * 10.0', '3\n', 'Number'),
        ]:
            with self.subTest(expression=expression):
                self.assertEqual(output(function('return ' + expression, result)), expected)

    def test_grouped_arguments_preserve_written_propagation_order(self):
        source = (
            'type Failure is either\n  Left\n  or Right\n'
            'def left() ret Outcome of Int because Failure =\n  return imperfect with Failure.Left\n'
            'def right() ret Outcome of Int because Failure =\n  return imperfect with Failure.Right\n'
            'def combine(left of Int, right of Int) ret Int =\n  return left + right\n'
            'def main() ret Outcome of Int because Failure =\n'
            '  let answer be call combine(right: (call right()?), left: ((call left()?)))\n'
            '  return perfect with answer\n'
        )
        self.assertEqual(output(source), 'imperfect(Failure.Right)\n')

    def test_grouped_boolean_guards_keep_short_circuiting(self):
        source = (
            'def wait forever() ret Bool =\n  return call wait forever()\n'
            'def main() ret Bool =\n'
            '  return (false and (call wait forever())) or (true or (call wait forever()))\n'
        )
        self.assertEqual(output(source, steps=100), 'true\n')

    def test_all_canonical_acceptance_outputs(self):
        for case in canonical_cases():
            with self.subTest(name=case.name):self.assertEqual(output(case.source.decode()),case.output)

    def test_existing_option_and_outcome_positive_values(self):
        cases=[c for c in builtin_cases() if c.output is not None]
        self.assertEqual(len(cases),54)
        for case in cases:
            with self.subTest(name=case.name):self.assertEqual(output(case.source.decode(),steps=100000),case.output)

    def test_functional_positive_expectations(self):
        for case in functional_cases():
            if case.output is not None:
                with self.subTest(name=case.name):self.assertEqual(output(case.source.decode(),steps=100000),case.output)

    def test_generated_source_and_independent_arithmetic_oracles(self):
        rng=random.Random(SEED);families=set()
        for i in range(128):
            generated=generated_case(rng,i);families.add(generated.family)
            with self.subTest(case=generated.case.name):self.assertEqual(output(generated.case.source.decode()),generated.expected)
        self.assertEqual(len(families),4)

    def test_written_argument_order_is_observable(self):
        cases={c.name:c for c in functional_cases()}
        for name in ['propagation_respects_written_argument_order','propagation_respects_written_record_order']:
            case=cases[name];self.assertEqual(output(case.source.decode()),'imperfect(Failure.Right)\n')

    def test_propagation_token_is_retained_in_all_postfix_forms(self):
        for expression in ['value?','(value)?','((value))?','(call identity(value: value))?','call identity(value: value)?']:
            source='def identity(value of Outcome of Int because String) ret Outcome of Int because String =\n  return value\n'+function('let value as Outcome of Int because String be imperfect with "reason"\nlet unwrapped be '+expression+'\nreturn perfect with unwrapped+1','Outcome of Int because String')
            with self.subTest(expression=expression):self.assertEqual(output(source),'imperfect("reason")\n')

    def test_projection_then_propagation_and_nested_constructor(self):
        source='type Box has\n  value of Outcome of Int because String\n'+function('let box be Box { value: perfect with 41 }\nreturn perfect with box.value?+1','Outcome of Int because String')
        self.assertEqual(output(source),'perfect(42)\n')
        source=function('let value as Outcome of (Outcome of Int because String) because String be perfect with imperfect with "inner"\nlet inner be value?\nlet number be inner?\nreturn perfect with number','Outcome of Int because String')
        self.assertEqual(output(source),'imperfect("inner")\n')

    def test_tail_call_frame_replacement(self):
        countdown=function('return when value is 0 then 42 otherwise (call countdown(value: value-1))','Int','countdown','value of Int')
        value,machine=run_source(countdown+function('return call countdown(value: 10000)'),frames=1,steps=1000000)
        self.assertEqual(value,42);self.assertEqual(machine.maximum_frames,1)

    def test_higher_order_tail_call_frame_replacement(self):
        source='def invoke(remaining of Int, using callback of Function(value of Int) ret (Int) requires []) ret Int =\n  return call callback(value: remaining)\ndef countdown(value of Int) ret Int =\n  return when value is 0 then 42 otherwise (call invoke(remaining: value-1, using: function countdown))\n'+function('return call countdown(value: 10000)')
        value,machine=run_source(source,frames=1,steps=1000000)
        self.assertEqual(value,42);self.assertEqual(machine.maximum_frames,1)

    def test_nontail_recursion_uses_explicit_frame_budget(self):
        source=function('return when value is 0 then 1 otherwise (1+call count(value: value-1))','Int','count','value of Int')+function('return call count(value: 1000)')
        with self.assertRaisesRegex(OracleLimit,'frame'):run_source(source,frames=8)

    def test_endless_recursion_and_repetition_obey_step_budget(self):
        recursion=function('return call main()')
        loop=function('return '+repeat('0','next with state+1'))
        for source in [recursion,loop]:
            with self.subTest(source=source):
                with self.assertRaisesRegex(OracleLimit,'step'):run_source(source,steps=1000,frames=1)

    def test_match_completion_remains_explicit(self):
        source=function('for each item in [1]\n  when item\n    is anything then\n      perform ()\nreturn 42')
        with self.assertRaisesRegex(OracleError,'without yield'):output(source)

    def test_closure_cannot_capture_an_implicit_outer_subject(self):
        source=function('let callback be function() ret Int =\n  return it\nreturn call callback()','Int','outer','value of Int')+function('return call outer(value: 42)')
        with self.assertRaisesRegex(OracleError,'unbound name it'):output(source)

    def test_for_each_does_not_replace_enclosing_subject(self):
        source=function('for each item in [1]\n  return it\nreturn 0','Int','outer','value of Int')+function('return call outer(value: 42)')
        self.assertEqual(output(source),'42\n')

    def test_named_closure_capture_is_a_snapshot(self):
        source=function('let saved be 40\nlet callback be function(value of Int) ret Int =\n  return saved+value\nlet result be '+match('true',[('is true','let saved be 100\nyield call callback(value: 2)'),('is false','yield 0')])+'return result')
        self.assertEqual(output(source),'42\n')

    def test_list_tails_share_underlying_storage(self):
        values=ListValue(tuple(range(10000)));tail=values
        for _ in range(9999):tail=tail.tail()
        self.assertIs(values.storage,tail.storage);self.assertEqual(tail.head(),9999);self.assertEqual(len(values),10000)

    def test_structural_equality_handles_shared_values(self):
        leaf=VariantValue('Tree','Leaf',42,True)
        first=leaf;second=VariantValue('Tree','Leaf',42,True)
        for _ in range(30):
            first=VariantValue('Tree','Branch',PairValue(first,first),True)
            second=VariantValue('Tree','Branch',PairValue(second,second),True)
        self.assertTrue(structural_equal(first,second))
        self.assertFalse(structural_equal(True,1));self.assertFalse(structural_equal(Fraction(1),1))

    def test_render_deep_values_iteratively_and_enforce_limits(self):
        value=42
        for _ in range(2000):value=present(value)
        text=render(value);self.assertEqual(text.count('present('),2000)
        with self.assertRaises(OracleLimit):render(value,limit=10)

    def test_exact_decimal_division_and_string_rendering(self):
        self.assertEqual(output(function('return 0.1+0.2','Number')),'3/10\n')
        self.assertEqual(output(function('return 1/3','Outcome of Number because ArithmeticIssue')),'perfect(1/3)\n')
        self.assertEqual(decode_string('"ação\\u{1f642}\\n"'),'ação🙂\n')
        self.assertEqual(render(PairValue('a\x00\n"',perfect(Fraction(1,3)))),'("a\\u{0}\\n\\\"", perfect(1/3))\n')

if __name__=='__main__':unittest.main()
