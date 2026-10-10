"""Generic callback, source delimiter and rule-composition regressions."""
from __future__ import annotations
from control_qualification import function
from narrative_cases import Cases, query


def advanced_cases():
    c=Cases()
    identity=function('return value','Int','identity','value of Int')
    c.good('query_function_reference_binder_boundary',identity+function('return '+query('[41]','item','then transform each to function identity as callback','then transform each to call callback(value: 42) as value'),'List of Int'),'[42]\n')
    long_name=function('return value','Int','first or zero','value of Int')
    c.good('query_escaped_function_reference_binder_boundary',long_name+function('return '+query('[41]','item','then transform each to function `first or zero` as callback','then transform each to call callback(value: 42) as value'),'List of Int'),'[42]\n')
    pairs='''def attach with any Zeta, Alpha(values of List of Zeta, extra of Alpha) ret List of (Pair of Zeta and Alpha) =
  return from values as item
    then transform each to (item, extra) as combined
'''
    c.good('query_generic_declaration_order',pairs+function('return call attach(values: [42], extra: "kept")','List of (Pair of Int and String)'),'[(42, "kept")]\n')
    c.good('query_generic_multiple_specializations',pairs+function('let first be call attach(values: [42], extra: "kept")\nlet second be call attach(values: ["ready"], extra: 42)\nreturn (first,second)','Pair of (List of (Pair of Int and String)) and (List of (Pair of String and Int))'),'([(42, "kept")], [("ready", 42)])\n')
    nested='''def attach nested with any Zeta, Alpha(values of List of Zeta, extra of Alpha) ret List of (List of (Pair of Zeta and Alpha)) =
  return from values as item
    then transform each to call attach(values: [item], extra: extra) as combined
'''
    c.good('nested_generic_query_callback_capture',pairs+nested+function('return call attach nested(values: [41,42], extra: "kept")','List of (List of (Pair of Int and String))'),'[[(41, "kept")], [(42, "kept")]]\n')
    selected='''def retain with any Zeta, Alpha(values of List of Zeta, key of Zeta, extra of Alpha) ret List of (Pair of Zeta and Alpha) where Zeta supports equality =
  return from values as item
    keep those where item is key
    then transform each to (item, extra) as combined
'''
    c.good('generic_query_callback_constraints',selected+function('return call retain(values: [41,42,42], key:42, extra:"kept")','List of (Pair of Int and String)'),'[(42, "kept"), (42, "kept")]\n')
    good='''def all equal with any Item(values of List of Item, key of Item) ret Bool where Item supports equality =
  return all values as item satisfy item is key
'''
    c.good('generic_quantifier_callback_constraints',good+function('return call all equal(values: [42,42], key:42)','Bool'),'true\n')
    c.bad('generic_quantifier_requires_declared_constraint',good.replace(' where Item supports equality','')+function('return 42'))
    c.good('query_closure_outer_value_retained',function('let numbers be [41,42]\nlet outer be 1\nlet callback be function() ret List of Int =\n  return '+query('numbers','item','then transform each to item + outer as value').replace('\n','\n  ')+'\nreturn call callback()','List of Int'),'[42, 43]\n')
    c.good('query_rule_predicate_uses_collection_callback','rule all positive for List of Int =\n  all it as item satisfy item > 0\n'+function('return '+query('[[1,2],[1,0],[42]]','row','keep those where row satisfies all positive'),'List of (List of Int)'),'[[1, 2], [42]]\n')
    c.good('set_inside_generic_function','def deduplicate with any Item(values of List of Item) ret Set of Item where Item supports equality =\n  return call unique values(in: values)\n'+function('return call ordered values(in: call deduplicate(values: [3,1,3,2]))','List of Int'),'[1, 2, 3]\n')
    c.bad('set_generic_missing_equality_constraint','def deduplicate with any Item(values of List of Item) ret Set of Item =\n  return call unique values(in: values)\n'+function('return 42'))
    return c.cases
