#!/usr/bin/env python3
"""Complete-program M02 acceptance with independent source execution oracles."""
from __future__ import annotations
import argparse
from dataclasses import dataclass
from pathlib import Path
import random
import sys
import tempfile
from typing import List, Optional, Sequence
from native_qualification import PROFILE_RANK, Qualification, SourceCase, source_case, run_command, SEED
from control_qualification import function, match
from record_graph_qualification import record, repeat
from variant_payload_qualification import variant
from option_outcome_qualification import option_match, outcome_match
from functional_oracle import output as oracle_output
from functional_boundaries import runtime_cases, type_budget_cases

ROOT = Path(__file__).resolve().parent.parent
PROFILE = 'm02-functional-complete'
PROFILE_RANK.setdefault(PROFILE, 12)
ISSUE = variant('Issue', [('Missing',None), ('Bad','String')])
OUT = 'Outcome of Int because Issue'
FINT = 'Function(value of Int) ret (Int) requires []'
IDENTITY = 'def identity with any Item(value of Item) ret Item =\n  return value\n'


def canonical_cases() -> List[SourceCase]:
    examples = ROOT/'docs/spec/v0.1/examples'
    cases = []
    def add(name,filename,entry,expected):
        source=(examples/filename).read_text()+entry
        cases.append(source_case(name,source,profile=PROFILE,output=expected,rules=('R012','R014','R016','R023','R025','R027','R047')))
    add('canonical_recursive_generic_tree','06-recursive-tree.rava','','7\n')
    add('canonical_higher_order_search','05-higher-order-search.rava','','present(14)\n')
    add('canonical_closure_subject','13-closure-subject.rava','','12\n')
    add('canonical_outcome_pipeline_known','02-outcome-pipeline.rava','\n'+function('return call compute(for: "known")','Outcome of Int because AppIssue'),'perfect(43)\n')
    add('canonical_outcome_pipeline_missing','02-outcome-pipeline.rava','\n'+function('return call compute(for: "missing")','Outcome of Int because AppIssue'),'imperfect(AppIssue.LookupFailed(LookupIssue.Missing))\n')
    add('canonical_recovery_continues','03-recovery-is-data.rava','\n'+function('return call recover(from: imperfect with Missing)'),'11\n')
    add('canonical_propagation_preserves_reason','03-recovery-is-data.rava','\n'+function('return call preserve(from: imperfect with Missing)','Outcome of Int because Issue'),'imperfect(Issue.Missing)\n')
    add('canonical_iteration_controls','09-iteration-controls.rava','\n'+function('perform call visit(in: [0, 2, -1, 3])\nperform call position view(in: [1, 2, 3])\nreturn 42'),'42\n')
    # Domain/import loading is owned by M04; the single-module declaration is
    # included when the frontend accepts the canonical source envelope.
    return cases


def functional_cases() -> List[SourceCase]:
    cases=[]
    def good(name,source,expected='42\n'):
        cases.append(source_case(name,source,profile=PROFILE,output=expected,rules=('R012','R013','R014','R015','R016','R018','R020','R023','R047','R048')))
    def bad(name,source,code='E_TYPE'):
        cases.append(source_case(name,source,profile=PROFILE,diagnostic=code,rules=('R013','R014','R015','R016','R020','R023')))

    good('alias_scalar_transparency','alias Count to Int\n'+function('let value as Count be 42\nreturn value'))
    good('alias_forward_chain','alias First to Second\nalias Second to Int\n'+function('let value as First be 42\nreturn value'))
    good('alias_record_identity',record('Box',[('value','Int')])+'alias Wrapped to Box\n'+function('let value as Wrapped be Box { value: 42 }\nreturn value.value'))
    good('alias_option','alias Maybe to Option of Int\n'+function('let value as Maybe be present with 42\nreturn '+option_match('value')))
    good('alias_outcome',ISSUE+'alias Result to '+OUT+'\n'+function('let result as Result be imperfect with Missing\nreturn '+outcome_match('result')))
    good('alias_recursive_nominal_guard',record('Node',[('value','Int'),('tail','Option of Link')])+'alias Link to Node\n'+function('let root be Node { value: 42, tail: absent }\nreturn root.value'))
    good('alias_function_signature','alias Callback to '+FINT+'\n'+function('return value+2','Int','add','value of Int')+function('let callback as Callback be function add\nreturn call callback(value: 40)'))
    bad('alias_direct_cycle','alias Loop to Loop\n'+function('return 42'))
    bad('alias_mutual_cycle','alias First to Second\nalias Second to First\n'+function('return 42'))
    bad('alias_unknown_type','alias MissingAlias to Unknown\n'+function('return 42'))
    bad('alias_duplicate_name','alias Amount to Int\nalias Amount to String\n'+function('return 42'),'E_SCOPE')
    bad('alias_nominal_collision',record('Amount',[('value','Int')])+'alias Amount to Int\n'+function('return 42'),'E_SCOPE')
    bad('alias_builtin_collision','alias Int to String\n'+function('return 42'),'E_SCOPE')

    good('generic_identity_int',IDENTITY+function('return call identity(value: 42)'))
    good('generic_identity_string',IDENTITY+function('return call identity(value: "ação🙂")','String'),'ação🙂\n')
    good('generic_multiple_instantiations',IDENTITY+function('let first_value be call identity(value: 40)\nlet other_value be call identity(value: "kept")\nreturn first_value+2'))
    good('generic_result_context',IDENTITY+function('let value as Option of Int be call identity(value: absent)\nreturn '+option_match('value')))
    good('generic_later_local_context',IDENTITY+function('return '+option_match('value'),'Int','unwrap','value of Option of Int')+function('let value be call identity(value: absent)\nreturn call unwrap(value: value)'))
    pick='def pick with any First, Second(first of First, second of Second) ret First =\n  return first\n'
    good('generic_two_type_parameters',pick+function('return call pick(second: "discarded", first: 42)'))
    good('generic_returned_pair','def pair with any First, Second(first of First, second of Second) ret Pair of First and Second =\n  return (first, second)\n'+function('let value be call pair(second: "x", first: 42)\nreturn value.left'))
    box='type Box with any Item has\n  value of Item\n'
    good('generic_record_constructor_context',box+function('let value as Box of (Int) be Box { value: 42 }\nreturn value.value'))
    good('generic_record_constructor_inference',box+function('let value be Box { value: 42 }\nreturn value.value'))
    good('generic_nested_records',box+function('let value as Box of (Box of (Int)) be Box { value: Box { value: 42 } }\nreturn value.value.value'))
    good('generic_record_function','type Box with any Item has\n  value of Item\n'+'def box with any Item(value of Item) ret Box of (Item) =\n  return Box { value: value }\n'+function('return call box(value: 42).value'))
    choice='type Choice with any Item is either\n  Value with Item\n  or Empty\n'
    good('generic_variant_payload_inference',choice+function('let value be Value with 42\nreturn '+match('value',[('is Value with item','yield item'),('is Empty','yield 0')])) )
    good('generic_variant_nullary_context',choice+function('let value as Choice of (Int) be Empty\nreturn '+match('value',[('is Value with item','yield item'),('is Empty','yield 42')])) )
    good('generic_variant_recursive_type','type Chain with any Item is either\n  End\n  or Link with Pair of Item and (Chain of (Item))\n'+function('let value as Chain of (Int) be Link with (42, End)\nreturn '+match('value',[('is End','yield 0'),('is Link with link','yield link.left')])) )
    good('generic_record_nominal_equality',box+function('let first_value as Box of (Int) be Box { value: 42 }\nlet second_value as Box of (Int) be Box { value: 42 }\nreturn first_value is second_value','Bool'),'true\n')
    eq='def same with any Item(left of Item, right of Item) ret Bool where Item supports equality =\n  return left is right\n'
    good('generic_equality_constraint',eq+function('return call same(left: [1, 2], right: [1, 2])','Bool'),'true\n')
    order='def smaller with any Item(left of Item, right of Item) ret Bool where Item supports order =\n  return left < right\n'
    good('generic_order_constraint',order+function('return call smaller(left: 41, right: 42)','Bool'),'true\n')
    good('generic_named_function_reference',IDENTITY+function('let callback as '+FINT+' be function identity\nreturn call callback(value: 42)'))
    good('generic_local_function_later_inference',IDENTITY+function('let callback be function identity\nreturn call callback(value: 42)'))
    bad('generic_wrong_arity',box+function('let value as Box of (Int, String) be Box { value: 42 }\nreturn 42'))
    bad('generic_missing_type_arguments',box+function('let value as Box be Box { value: 42 }\nreturn 42'))
    bad('generic_record_type_argument_identity',box+function('let first_value as Box of (Int) be Box { value: 42 }\nlet second_value as Box of (String) be Box { value: "42" }\nreturn first_value is second_value','Bool'))
    bad('generic_unused_body_type_error','def invalid with any Item(value of Item) ret Item =\n  return 42\n'+function('return 42'))
    bad('generic_unused_body_illegal_projection','def invalid with any Item(value of Item) ret Int =\n  return value.missing\n'+function('return 42'))
    bad('generic_missing_equality_constraint','def same with any Item(left of Item, right of Item) ret Bool =\n  return left is right\n'+function('return 42'))
    bad('generic_unsupported_order',order+function('return call smaller(left: true, right: false)','Bool'))
    bad('generic_equality_of_function',eq+function('return value','Int','id','value of Int')+function('return call same(left: function id, right: function id)','Bool'))
    bad('generic_local_reference_is_monomorphic',IDENTITY+function('let callback be function identity\nlet first_value be call callback(value: 42)\nlet second_value be call callback(value: "x")\nreturn first_value'))
    bad('generic_same_variable_conflict','def first with any Item(left of Item, right of Item) ret Item =\n  return left\n'+function('return call first(left: 42, right: "42")'))
    bad('generic_duplicate_parameter','def identity with any Item, Item(value of Item) ret Item =\n  return value\n'+function('return 42'),'E_SCOPE')

    good('pair_literal_projection',function('let pair be (40, 2)\nreturn pair.left+pair.right'))
    good('pair_destructuring',function('return '+match('(40, 2)',[('is (left_value, right_value)','yield left_value+right_value')])))
    good('pair_record_field',record('Container',[('value','Pair of Int and String')])+function('let value be Container { value: (42, "x") }\nreturn value.value.left'))
    good('pair_nested_option_payload',function('let value as Option of (Pair of Int and String) be present with (42, "x")\nreturn '+option_match('value','yield item.left','yield 0')))
    good('pair_structural_equality',function('return (42, [1, 2]) is (42, [1, 2])','Bool'),'true\n')
    good('pair_returned_child',function('return (42, "x")','Pair of Int and String','make')+function('return call make().left'))
    bad('pair_pattern_on_scalar',function('return '+match('42',[('is (left_value, right_value)','yield left_value')])) )
    bad('pair_field_unknown',function('let pair be (40, 2)\nreturn pair.third'))
    bad('pair_duplicate_bindings',function('return '+match('(40, 2)',[('is (value, value)','yield value')])),'E_SCOPE')
    bad('pair_incompatible_annotation',function('let pair as Pair of Int and String be (42, true)\nreturn 42'))

    good('list_literal_tail',function('return '+match('[1, 42]',[('is empty','yield 0'),('has first as head and rest as tail','yield '+match('tail',[('is empty','yield 0'),('has first as second and rest as rest','yield second')]))])))
    good('list_returned_tail',function('when values\n  is empty then\n    return values\n  has first as head and rest as tail then\n    return tail','List of Int','tail','values of List of Int')+function('return call tail(values: [0, 42])','List of Int'),'[42]\n')
    good('list_empty_later_context',function('return '+match('values',[('is empty','yield 42'),('has first as head and rest as tail','yield head')]),'Int','head','values of List of Int')+function('let values be []\nreturn call head(values: values)'))
    good('list_nested_empty_context',function('let values as List of (List of Int) be [[], [42]]\nreturn '+match('values',[('is empty','yield 0'),('has first as head and rest as tail','yield '+match('head',[('is empty','yield 42'),('has first as first_item and rest as rest','yield 0')]))])))
    good('list_structural_equality',function('return [1, 2, 42] is [1, 2, 42]','Bool'),'true\n')
    good('list_order_preserved',function('return [1, 2] != [2, 1]','Bool'),'true\n')
    good('list_record_payload',record('Box',[('value','Int')])+function('let values be [Box { value: 42 }]\nreturn '+match('values',[('is empty','yield 0'),('has first as head and rest as tail','yield head.value')])) )
    good('list_option_payloads',function('let values as List of (Option of Int) be [absent, present with 42]\nreturn '+match('values',[('is empty','yield 0'),('has first as head and rest as tail','yield '+match('tail',[('is empty','yield 0'),('has first as second and rest as rest','yield '+option_match('second'))]))])))
    good('list_tail_alias_is_shared_value',function('let original be [1, 42]\nlet tail_value be '+match('original',[('is empty','yield original'),('has first as head and rest as tail','yield tail')])+'return (original is [1, 42]) and (tail_value is [42])','Bool'),'true\n')
    good('list_match_guard_fallthrough',function('return '+match('[42]',[('has first as head and rest as tail where head<0','yield 0'),('has first as head and rest as tail','yield head'),('is empty','yield 0')])) )
    good('list_function_return_inference',function('return []','List of Int','make')+function('return '+match('call make()',[('is empty','yield 42'),('has first as head and rest as tail','yield head')])) )
    bad('list_element_type_mismatch',function('let values be [1, true]\nreturn 42'))
    bad('list_empty_undetermined',function('let values be []\nreturn 42'),'E_UNDETERMINED_TYPE')
    bad('list_tail_type_mismatch',function('return '+match('[1, 2]',[('is empty','yield 0'),('has first as head and rest as tail','yield tail')])) )
    bad('list_incomplete_empty_only',function('return '+match('[42]',[('is empty','yield 0')])),'E_EXHAUSTIVE')
    bad('list_incomplete_cons_only',function('return '+match('[42]',[('has first as head and rest as tail','yield head')])),'E_EXHAUSTIVE')
    bad('list_guard_is_not_complete',function('return '+match('[42]',[('is empty','yield 0'),('has first as head and rest as tail where true','yield head')])),'E_EXHAUSTIVE')
    bad('list_duplicate_pattern',function('return '+match('[42]',[('is empty','yield 0'),('is empty','yield 1'),('has first as head and rest as tail','yield head')])),'E_UNREACHABLE')
    bad('list_pattern_duplicate_names',function('return '+match('[42]',[('is empty','yield 0'),('has first as value and rest as value','yield 42')])),'E_SCOPE')
    bad('list_cons_on_record',record('Box',[('value','Int')])+function('return '+match('Box { value: 42 }',[('has first as head and rest as tail','yield 42'),('otherwise','yield 0')])) )

    good('closure_zero_arguments',function('let stored be 42\nlet callback be function() ret Int =\n  return stored\nreturn call callback()'))
    good('closure_one_argument_subject',function('let stored be 40\nlet callback be function(value of Int) ret Int =\n  return stored+it\nreturn call callback(value: 2)'))
    good('closure_multiple_labels',function('let stored be 2\nlet callback be function(left of Int, right of Int) ret Int =\n  return stored+left+right\nreturn call callback(right: 30, left: 10)'))
    good('closure_named_function_value',function('return value+2','Int','add','value of Int')+function('let callback be function add\nreturn call callback(value: 40)'))
    good('closure_function_reference_no_invocation',function('return call forever()','Int','forever')+function('let callback be function forever\nreturn 42'))
    make=function('let stored be offset\nlet callback be function(value of Int) ret Int =\n  return stored+value\nreturn callback',FINT,'make','offset of Int')
    good('closure_distinct_environments',make+function('let first_callback be call make(offset: 20)\nlet second_callback be call make(offset: 10)\nreturn call first_callback(value: 2)+call second_callback(value: 10)'))
    good('closure_captures_record',record('Box',[('value','Int')])+function('let box be Box { value: 40 }\nlet callback be function(value of Int) ret Int =\n  return box.value+value\nreturn callback',FINT,'make')+function('let callback be call make()\nreturn call callback(value: 2)'))
    good('closure_captures_another_function',make+function('let base be call make(offset: 30)\nlet callback be function(value of Int) ret Int =\n  return call base(value: value)+2\nreturn call callback(value: 10)'))
    nested_type='Function(extra of Int) ret ('+FINT+') requires []'
    nested=function('let first_value be seed\nlet outer be function(extra of Int) ret '+FINT+' =\n  let second_value be extra\n  let inner be function(value of Int) ret Int =\n    return first_value+second_value+value\n  return inner\nreturn outer',nested_type,'make nested','seed of Int')
    good('closure_nested_returns',nested+function('let outer be call make nested(seed: 20)\nlet inner be call outer(extra: 10)\nreturn call inner(value: 12)'))
    good('closure_subject_capture_named',function('let stored be it\nlet callback be function() ret Int =\n  return stored\nreturn call callback()','Int','capture','value of Int')+function('return call capture(value: 42)'))
    good('closure_in_record',record('Callbacks',[('callback',FINT)])+function('return value+2','Int','add','value of Int')+function('let saved be Callbacks { callback: function add }\nlet callback be saved.callback\nreturn call callback(value: 40)'))
    good('closure_in_variant',variant('Callable',[('Callback',FINT),('Missing',None)])+function('return value+2','Int','add','value of Int')+function('return '+match('Callback with function add',[('is Callback with callback','yield call callback(value: 40)'),('is Missing','yield 0')])) )
    good('closure_in_list',function('return value+2','Int','add','value of Int')+function('let callbacks be [function add]\nreturn '+match('callbacks',[('is empty','yield 0'),('has first as callback and rest as tail','yield call callback(value: 40)')])) )
    good('closure_parameter_subject_is_its_own',function('let callback be function(value of Int) ret Int =\n  return it\nreturn call callback(value: 42)','Int','outer','value of Int')+function('return call outer(value: 0)'))
    good('closure_in_pipeline_keeps_named_capture',function('let captured be 40\nreturn take 1\n  then function(value of Int) ret Int =\n    return value+captured\n  then call it(value: 2)\n  yield it'))
    good('closure_return_does_not_leave_creator',function('let callback be function(value of Int) ret Int =\n  return value+1\nlet result be call callback(value: 40)\nreturn result+1'))
    hof='def apply with any Item(value of Item, using callback of Function(value of Item) ret (Item) requires []) ret Item =\n  return call callback(value: value)\n'
    good('generic_closure_argument',hof+make+function('let callback be call make(offset: 2)\nreturn call apply(value: 40, using: callback)'))
    good('generic_function_reference_argument',hof+IDENTITY+function('return call apply(value: 42, using: function identity)'))
    good('closure_conditional_value',function('return value+2','Int','add','value of Int')+function('return value-2','Int','subtract','value of Int')+function('let callback be when true then (function add) otherwise (function subtract)\nreturn call callback(value: 40)'))
    good('closure_return_from_match',make+function('let callback be '+match('true',[('is true','yield call make(offset: 2)'),('is false','yield call make(offset: 0)')])+'return call callback(value: 40)'))
    bad('closure_inherited_subject_removed',function('let callback be function() ret Int =\n  return it\nreturn 42','Int','outer','value of Int')+function('return call outer(value: 1)'),'E_SUBJECT')
    bad('closure_multiple_parameters_have_no_subject',function('let callback be function(first_value of Int, second_value of Int) ret Int =\n  return it\nreturn 42'),'E_SUBJECT')
    bad('closure_unknown_capture',function('let callback be function() ret Int =\n  return missing\nreturn 42'),'E_SCOPE')
    bad('closure_binding_not_recursive',function('let callback be function() ret Int =\n  return call callback()\nreturn 42'),'E_SCOPE')
    bad('closure_wrong_result',function('let callback be function(value of Int) ret Int =\n  return true\nreturn 42'))
    bad('closure_wrong_argument',make+function('let callback be call make(offset: 2)\nreturn call callback(value: "40")'))
    bad('closure_missing_label',make+function('let callback be call make(offset: 2)\nreturn call callback()'),'E_LABEL')
    bad('closure_unknown_label',make+function('let callback be call make(offset: 2)\nreturn call callback(other: 40)'),'E_LABEL')
    bad('closure_duplicate_label',make+function('let callback be call make(offset: 2)\nreturn call callback(value: 40, value: 2)'),'E_LABEL')
    bad('closure_equality',make+function('let callback be call make(offset: 2)\nreturn callback is callback','Bool'))
    bad('closure_nested_data_equality',record('CallbackBox',[('callback',FINT)])+make+function('let box be CallbackBox { callback: call make(offset: 2) }\nreturn box is box','Bool'))
    bad('closure_list_equality',make+function('let callbacks be [call make(offset: 2)]\nreturn callbacks is callbacks','Bool'))
    bad('closure_option_equality',make+function('let callback as Option of ('+FINT+') be present with call make(offset: 2)\nreturn callback is callback','Bool'))
    bad('closure_skip_cannot_cross_function',function('for each value in [42]\n  let callback be function() ret Unit =\n    skip\n  perform call callback()\nreturn 42'),'E_EXIT_TARGET')
    bad('closure_finish_cannot_cross_function',function('return repeat with state be 0\n  let callback be function() ret Int =\n    finish with 42\n  finish with call callback()'),'E_EXIT_TARGET')
    bad('closure_yield_without_own_block',function('let callback be function() ret Int =\n  yield 42\nreturn 42'),'E_EXIT_TARGET')
    bad('closure_unused_missing_return',function('let callback be function() ret Unit =\n  let unused be 42\nreturn 42'),'E_MISSING_RETURN')

    good('foreach_empty_input_skips_body',function('let values as List of Int be []\nfor each value in values\n  return 0\nreturn 42'))
    good('foreach_returns_selected_value',function('for each value in [0, 1, 42]\n  when value\n    is 42 then\n      return value\n    otherwise\n      perform ()\n      yield ()\nreturn 0'))
    good('foreach_skip_reaches_next_item',function('for each value in [0, 42]\n  when value\n    is 0 then\n      skip\n    otherwise\n      return value\nreturn 0'))
    good('foreach_stop_skips_remaining_items',function('for each value in [-1, 0]\n  when value\n    is -1 then\n      stop\n    otherwise\n      return 0\nreturn 42'))
    good('foreach_nested_stop_targets_inner',function('for each outer in [1, 42]\n  for each inner in [0, 1]\n    stop\n  when outer\n    is 42 then\n      return outer\n    otherwise\n      yield ()\nreturn 0'))
    good('foreach_nested_skip_targets_inner',function('for each outer in [42]\n  for each inner in [0, 1]\n    skip\n  return outer\nreturn 0'))
    good('foreach_item_scope_restored',function('let value be 42\nfor each value in [0, 1]\n  perform ()\nreturn value'))
    good('foreach_outer_subject_preserved',function('for each value in [1]\n  return it\nreturn 0','Int','visit','outer of Int')+function('return call visit(outer: 42)'))
    good('foreach_repeat_next_exits_to_repeat',function('return repeat with state be 0\n  when state\n    is 2 then\n      finish with 42\n    otherwise\n      for each value in [1]\n        next with state+1\n      finish with 0'))
    good('foreach_skip_from_nested_repeat',function('for each value in [0, 42]\n  let chosen be repeat with state be 0\n    when value\n      is 0 then\n        skip\n      otherwise\n        finish with value\n  return chosen\nreturn 0'))
    good('foreach_stop_from_nested_repeat',function('for each value in [1]\n  let chosen be repeat with state be 0\n    stop\nreturn 42'))
    good('foreach_match_yield_is_local',function('for each value in [42]\n  let chosen be '+match('value',[('is anything','yield value')]).replace('\n','\n  ').rstrip()+'\n  return chosen\nreturn 0'))
    good('foreach_ordinal_value_type',function('for each value with index offset in [40, 41, 42]\n  when value\n    is 42 then\n      return offset.value is call size(of: [0, 1])\n    otherwise\n      yield ()\nreturn false','Bool'),'true\n')
    good('foreach_position_value_type',function('for each value at position ordinal in [40, 41, 42]\n  when value\n    is 42 then\n      return ordinal.value is call size(of: [0, 1, 2])\n    otherwise\n      yield ()\nreturn false','Bool'),'true\n')
    bad('foreach_nonlist',function('for each value in 42\n  perform ()\nreturn 42'))
    bad('foreach_yield_is_not_mapping',function('for each value in [42]\n  yield value\nreturn 42'),'E_EXIT_TARGET')
    bad('foreach_binding_does_not_escape',function('for each value in [42]\n  perform ()\nreturn value'),'E_SCOPE')
    bad('foreach_index_is_not_int',function('for each value with index offset in [42]\n  return offset\nreturn 0'))
    bad('foreach_position_is_not_index',function('for each value at position ordinal in [42]\n  let index as Index be ordinal\n  perform ()\nreturn 42'))
    bad('foreach_next_without_repeat',function('for each value in [42]\n  next with value\nreturn 42'),'E_EXIT_TARGET')
    bad('foreach_duplicate_ordinal_binding',function('for each value with index value in [42]\n  perform ()\nreturn 42'),'E_SCOPE')

    good('division_exact_outcome',function('return 1/3','Outcome of Number because ArithmeticIssue'),'perfect(1/3)\n')
    good('division_zero_outcome',function('return 1/0','Outcome of Number because ArithmeticIssue'),'imperfect(ArithmeticIssue.DivisionByZero)\n')
    good('division_composes_propagated_exact_values',function('let first_value be (1/3)?\nlet second_value be (1/6)?\nreturn perfect with first_value+second_value','Outcome of Number because ArithmeticIssue'),'perfect(0.5)\n')
    good('division_words_same_contract',function('return 7 divided by 2','Outcome of Number because ArithmeticIssue'),'perfect(3.5)\n')
    good('division_number_operands',function('return 0.1/0.3','Outcome of Number because ArithmeticIssue'),'perfect(1/3)\n')
    good('division_zero_is_recoverable',function('return '+match('1/0',[('is perfect with value','yield 0'),('is imperfect with reason','yield 42')])) )
    bad('division_mixed_numeric_types',function('return 1/0.5','Outcome of Number because ArithmeticIssue'))
    bad('division_is_not_plain_number',function('return 1/3','Number'))

    combine=function('return left+right','Int','combine','left of Int, right of Int')
    errors=variant('Failure',[('Left',None),('Right',None)])
    good('propagation_respects_written_argument_order',errors+combine+function('let value be call combine(right: (imperfect with Failure.Right)?, left: (imperfect with Failure.Left)?)\nreturn perfect with value','Outcome of Int because Failure'),'imperfect(Failure.Right)\n')
    good('propagation_respects_written_record_order',errors+record('Both',[('left','Int'),('right','Int')])+function('let value be Both { right: (imperfect with Failure.Right)?, left: (imperfect with Failure.Left)? }\nreturn perfect with value','Outcome of Both because Failure'),'imperfect(Failure.Right)\n')
    good('propagation_inside_list_element',errors+function('let values be [1, (imperfect with Failure.Left)?, 42]\nreturn perfect with values','Outcome of (List of Int) because Failure'),'imperfect(Failure.Left)\n')
    good('propagation_short_circuit_or',ISSUE+function('let result be true or ((imperfect with Missing)? > 0)\nreturn perfect with result','Outcome of Bool because Issue'),'perfect(true)\n')
    good('propagation_short_circuit_and',ISSUE+function('let result be false and ((imperfect with Missing)? > 0)\nreturn perfect with result','Outcome of Bool because Issue'),'perfect(false)\n')
    good('closure_propagation_stays_local',ISSUE+function('let callback be function() ret '+OUT+' =\n  let value be (imperfect with Missing)?\n  return perfect with value\nlet result be call callback()\nreturn '+outcome_match('result')))
    good('foreach_propagation_exits_function',ISSUE+function('for each item in [present with 1]\n  let value as '+OUT+' be imperfect with Missing\n  let required be value?\n  perform ()\nreturn perfect with 0',OUT),'imperfect(Issue.Missing)\n')
    bad('outcome_unused_inside_closure',ISSUE+function('let callback be function() ret Int =\n  let result as '+OUT+' be perfect with 42\n  return 42\nreturn 42'),'E_UNCONSUMED_RESULT')
    bad('outcome_unused_loop_local',ISSUE+function('for each value in [42]\n  let result as '+OUT+' be perfect with value\n  perform ()\nreturn 42'),'E_UNCONSUMED_RESULT')
    phantom='type Marker with any Item has\n  value of Int\n'
    good('generic_phantom_parameter_equality',phantom+function('let first_value as Marker of ('+FINT+') be Marker { value: 42 }\nlet second_value as Marker of ('+FINT+') be Marker { value: 42 }\nreturn first_value is second_value','Bool'),'true\n')
    bad('generic_phantom_type_identity',phantom+function('let first_value as Marker of (Int) be Marker { value: 42 }\nlet second_value as Marker of (String) be Marker { value: 42 }\nreturn first_value is second_value','Bool'))
    pure=function('return value+2','Int','pure','value of Int')
    broad='Function(value of Int) ret (Int) requires [Console]'
    good('function_subeffecting_storage',pure+function('let callback as '+broad+' be function pure\nreturn 42'))
    good('function_subeffecting_record_field',pure+record('Holder',[('callback',broad)])+function('let saved be Holder { callback: function pure }\nreturn 42'))
    good('function_subeffecting_return',pure+function('return function pure',broad,'choose')+function('let callback be call choose()\nreturn 42'))
    good('function_subeffecting_closure',function('let callback as '+broad+' be function(value of Int) ret Int =\n  return value+2\nreturn 42'))
    effectful='def effectful(value of Int) ret Int requires [Console] =\n  return value\n'
    bad('indirect_effect_declaration_required',effectful+function('let callback be function effectful\nreturn call callback(value: 42)'),'E_EFFECT')
    bad('closure_declared_effect_reaches_call',function('let callback be function(value of Int) ret Int requires [Console] =\n  return value\nreturn call callback(value: 42)'),'E_EFFECT')
    good('outcome_alias_is_consumed',ISSUE+function('let original as '+OUT+' be perfect with 42\nlet forwarded be original\nreturn '+outcome_match('forwarded')))
    body='let result as '+OUT+' be perfect with 42\nfor each value in values\n  when result\n    is perfect with item then\n      yield ()\n    is imperfect with reason then\n      yield ()\nreturn 42'
    bad('outcome_loop_may_skip_consumption',ISSUE+function(body,'Int','choose','values of List of Int')+function('return call choose(values: [])'),'E_UNCONSUMED_RESULT')
    bad('foreach_match_completion_required',function('for each item in [1]\n  when item\n    is anything then\n      perform ()\nreturn 42'),'E_MISSING_RETURN')
    good('list_extract_first_present',function('return '+option_match('extract first from [42]')))
    good('list_extract_first_absent',function('let values as List of Int be []\nreturn '+option_match('extract first from values')))
    good('list_append_preserves_original',function('let original be [1, 2]\nlet added be call append(value: 42, to: original)\nreturn (original is [1, 2]) and (added is [1, 2, 42])','Bool'),'true\n')
    good('list_concatenation_order',function('return call concatenate lists(left: [1, 2], right: [42])','List of Int'),'[1, 2, 42]\n')
    good('list_total_exact_number',function('return call total(in: [0.1, 0.2])','Number'),'0.3\n')
    good('list_total_empty_integer',function('let values as List of Int be []\nreturn call total(in: values)'),'0\n')
    good('list_average_exact',function('return call average(in: [1, 2])','Option of Number'),'present(1.5)\n')
    good('list_average_empty',function('let values as List of Int be []\nreturn call average(in: values)','Option of Number'),'absent\n')
    good('list_minimum_keeps_type',function('return call minimum(in: [42, 100, 99])','Option of Int'),'present(42)\n')
    good('list_maximum_keeps_type',function('return call maximum(in: [0.1, 0.2])','Option of Number'),'present(0.2)\n')
    for label in ['capture0','capture1','_closure','_callee','_arg0']:
        good('closure_internal_label_hygiene_'+label,function('let first_value be 20\nlet second_value be 20\nlet callback be function('+label+' value of Int) ret Int =\n  return first_value+second_value+value\nreturn call callback('+label+': 2)'))
    names=record('RavaData0',[('value','Int')])+record('RavaClosure1',[('value','Int')])+record('RavaEnvironment2',[('value','Int')])+function('return value+1','Int','_rava_dispatch3','value of Int')
    good('generated_names_preserve_user_declarations',names+function('let stored be RavaData0 { value: 40 }\nlet callback be function(value of Int) ret Int =\n  return call _rava_dispatch3(value: stored.value+value)\nreturn call callback(value: 1)'))
    generic_closure='def make with any Zeta, Alpha(left of Zeta, right of Alpha) ret Function(value of Zeta) ret (Pair of Zeta and Alpha) requires [] =\n  let saved be right\n  let callback be function(value of Zeta) ret Pair of Zeta and Alpha =\n    return (value, saved)\n  return callback\n'
    good('generic_closure_declaration_order',generic_closure+function('let callback be call make(left: 0, right: "kept")\nlet pair be call callback(value: 42)\nreturn pair.left'))
    good('generic_closure_distinct_specializations',generic_closure+function('let numeric be call make(left: 0, right: "kept")\nlet textual be call make(left: "unused", right: 42)\nlet result be call textual(value: "selected")\nreturn result.right'))
    good('primitive_function_value',function('let convert be function as number\nreturn call convert(value: 42)','Number'))
    good('generic_primitive_function_value',function('let extend be function append\nreturn call extend(value: 42, to: [1])','List of Int'),'[1, 42]\n')
    mapper=function('return when item is 0 then (imperfect with "zero") otherwise (perfect with item)','Outcome of Int because String','choose','item of Int')
    good('map_outcomes_keeps_imperfect_values',mapper+function('return call map outcomes(in: [0, 42], using: function choose)','List of (Outcome of Int because String)'),'[imperfect("zero"), perfect(42)]\n')
    good('map_outcomes_empty_skips_callback',function('return call forever(item: item)','Outcome of Int because String','forever','item of Int')+function('let values as List of Int be []\nreturn call map outcomes(in: values, using: function forever)','List of (Outcome of Int because String)'),'[]\n')
    good('map_outcomes_captured_callback',function('let stored be 40\nlet callback be function(item of Int) ret Outcome of Int because String =\n  return perfect with item+stored\nreturn call map outcomes(in: [1, 2], using: callback)','List of (Outcome of Int because String)'),'[perfect(41), perfect(42)]\n')
    good('map_outcomes_callback_propagation_is_local',function('let result as Outcome of Int because String be when item is 0 then (imperfect with "zero") otherwise (perfect with item)\nlet number be result?\nreturn perfect with number','Outcome of Int because String','choose','item of Int')+function('return call map outcomes(in: [0, 42], using: function choose)','List of (Outcome of Int because String)'),'[imperfect("zero"), perfect(42)]\n')
    bad('inference_occurs_check',function('let values be []\nlet next_values be call append(value: values, to: values)\nreturn 42'))
    return cases


@dataclass(frozen=True)
class GeneratedFunctional:
    case: SourceCase
    family: str
    expected: str


def exact_text(value)->str:
    """A Number as Rava shows it, found by searching for a power of ten its denominator divides:
    the exact decimal when there is one, otherwise the reduced fraction."""
    for places in range(64):
        scale=10**places
        if scale%value.denominator==0:
            digits=str(abs(value.numerator)*(scale//value.denominator)).rjust(places+1,'0')
            sign='-' if value<0 else ''
            return sign+digits if places==0 else f'{sign}{digits[:-places]}.{digits[-places:]}'
    return f'{value.numerator}/{value.denominator}'

def generated_case(rng: random.Random,index:int)->GeneratedFunctional:
    family=index%4
    if family==0:
        captured=rng.randrange(-10**30,10**30);argument=rng.randrange(-10**30,10**30);factor=rng.randrange(-19,20)
        source='def apply with any Item(value of Item, using callback of Function(value of Item) ret (Item) requires []) ret Item =\n  return call callback(value: value)\n'+function(f'let saved be {captured}\nlet callback be function(value of Int) ret Int =\n  return saved+value*({factor})\nreturn call apply(using: callback, value: {argument})')
        expected=f'{captured+argument*factor}\n';name='captured_generic'
    elif family==1:
        threshold=rng.randrange(-20,21);values=[rng.randrange(-50,51) for _ in range(rng.randrange(0,35))]
        selected=next((v for v in values if v>=threshold),None)
        search=(ROOT/'docs/spec/v0.1/examples/05-higher-order-search.rava').read_text().split('\ndef large')[0]+'\n'
        source=search+function(f'let saved be {threshold}\nlet predicate be function(item of Int) ret Bool =\n  return it>=saved\nreturn call first matching(in: {values}, where: predicate)','Option of Int')
        expected='absent\n' if selected is None else f'present({selected})\n';name='generic_search'
    elif family==2:
        left=rng.randrange(-1000,1001);right=rng.randrange(-1000,1001);divide=rng.randrange(0,13)
        source=function(f'let quotient be ({left}/{divide})?\nreturn perfect with quotient+call as number(value: {right})','Outcome of Number because ArithmeticIssue')
        from fractions import Fraction
        expected='imperfect(ArithmeticIssue.DivisionByZero)\n' if divide==0 else f'perfect({exact_text(Fraction(left,divide)+right)})\n';name='exact_outcome'
    else:
        values=[rng.randrange(-10**20,10**20) for _ in range(rng.randrange(1,20))]
        tree_source=(ROOT/'docs/spec/v0.1/examples/06-recursive-tree.rava').read_text().split('\ndef main')[0]+'\n'
        def expression(items):
            if len(items)==1:return f'Leaf with {items[0]}'
            split=len(items)//2
            return f'Branch with (({expression(items[:split])}), ({expression(items[split:])}))'
        source=tree_source+function('let tree as Tree of (Int) be '+expression(values)+'\nreturn call sum leaves(in: tree)')
        expected=f'{sum(values)}\n';name='recursive_generic_tree'
    case=source_case(f'generated_{name}_{index:04}',source,profile=PROFILE,output=expected,rules=('R014','R015','R019','R023','R027'))
    return GeneratedFunctional(case,name,expected)


class FunctionalQualification(Qualification):
    def __init__(self,*args,case_filter:str='',boundaries:bool=False,reference:bool=False,**kwargs):
        super().__init__(*args,**kwargs);self.case_filter=case_filter;self.boundaries=boundaries;self.reference=reference
    def reference_test(self,case):
        if not self.reference or case.output is None:return
        source,_=self.new_source(case.source)
        observed=self.invoke(['reference',source])
        problem=self.process_problem(observed)
        if not problem and (observed.stdout!=case.output or observed.stderr):problem='reference result differs from the source oracle and expected native output'
        self.record('reference_'+case.name,not problem,category='reference_execution',processes=[observed],problem=problem,source=case.source,rules=case.rules)

    def runtime_boundaries(self):
        for case in runtime_cases():
            source,executable=self.new_source(case.source.encode());built=self.invoke(['build',source,'-o',executable]);processes=[built];problem=self.process_problem(built)
            if not problem:
                env={k:v for k,v in self.environment.items() if not k.startswith('RAVA_')};env.update(case.environment)
                result=run_command([executable],cwd=source.parent,environment=env,timeout=self.timeout);processes.append(result)
                problem=self.process_problem(result,case.exit_code)
                if not problem and (result.stdout!=case.expected or case.message not in result.stderr):problem='bounded functional execution differs from its expected result'
            if not problem:self.release_executable(executable)
            self.record(case.name,not problem,category='functional_runtime',processes=processes,problem=problem,source=case.source.encode(),rules=('R019','R020','R047','R048'))
        for name,text in type_budget_cases():
            source,_=self.new_source(text.encode());result=self.invoke(['check',source,'--json']);problem=self.diagnostic_problem(result,'E_LIMIT')
            self.record(name,not problem,category='type_budget',processes=[result],problem=problem,source=text.encode(),rules=('R013','R014','R015'))

    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():raise ValueError('build the compiler and runtime before qualification')
        cases=canonical_cases()+functional_cases()
        if self.case_filter:cases=[c for c in cases if self.case_filter in c.name]
        if not cases:raise ValueError('case filter matched no source cases')
        with tempfile.TemporaryDirectory(prefix='rava complete functional ') as folder:
            self.root=Path(folder)
            for case in cases:
                if case.output is not None:
                    wanted=oracle_output(case.source.decode(),steps=20_000_000)
                    if wanted!=case.output:raise ValueError(f'{case.name}: independent source oracle {wanted!r} differs from {case.output!r}')
                self.source_test(case)
                self.reference_test(case)
            rng=random.Random(self.seed)
            for i in range(self.generated):
                generated=generated_case(rng,i)
                if oracle_output(generated.case.source.decode())!=generated.expected:raise ValueError('generated source oracle mismatch')
                self.source_test(generated.case)
                self.reference_test(generated.case)
            if self.boundaries:self.runtime_boundaries()
            if self.malformed:self.malformed_tests([c.source for c in cases if c.output is not None])
        report=self.write_report();report['case_filter']=self.case_filter;report['boundaries']=self.boundaries;report['reference']=self.reference
        report['generated_functional_programs']=self.generated;report['generated_arithmetic_cases']=0
        self.report.write_text(__import__('json').dumps(report,indent=2,ensure_ascii=False)+'\n')
        return report


def main(arguments:Optional[Sequence[str]]=None)->int:
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--compiler',type=Path,required=True);p.add_argument('--runtime',type=Path,required=True);p.add_argument('--report',type=Path,required=True)
    p.add_argument('--generated',type=int,default=64);p.add_argument('--malformed',type=int,default=256);p.add_argument('--timeout',type=float,default=90)
    p.add_argument('--seed',type=int,default=SEED);p.add_argument('--filter',default='');p.add_argument('--boundaries',action='store_true');p.add_argument('--reference',action='store_true')
    a=p.parse_args(arguments)
    if a.generated<0 or a.malformed<0 or a.timeout<=0:p.error('counts must be nonnegative and timeout positive')
    q=FunctionalQualification(a.compiler,a.runtime,a.report,profile=PROFILE,generated=a.generated,malformed=a.malformed,timeout=a.timeout,seed=a.seed,case_filter=a.filter,boundaries=a.boundaries,reference=a.reference)
    try:r=q.run()
    except (ValueError,OSError) as e:print(str(e),file=sys.stderr);return 2
    print(r['counts']);return 0 if r['success'] else 1

if __name__=='__main__':sys.exit(main())
