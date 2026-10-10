"""Evaluation-order, termination and source-budget cases for M03."""
from __future__ import annotations
from dataclasses import dataclass
from typing import Dict, List
from control_qualification import function
from narrative_cases import query


@dataclass(frozen=True)
class RuntimeCase:
    name: str
    source: str
    output: str
    code: int
    environment: Dict[str,str]
    message: str = ''


def runtime_cases() -> List[RuntimeCase]:
    budget={'RAVA_MAX_STEPS':'5000','RAVA_MAX_FRAMES':'8','RAVA_MAX_HEAP_BYTES':'1048576'}
    forever=function('return call forever()','Bool','forever')
    predicate=function('return when value is 0 then false otherwise call forever()','Bool','predicate','value of Int')
    short_true=function('return when value is 0 then true otherwise call forever()','Bool','predicate','value of Int')
    result=[]
    def case(name,source,expected='',code=70):
        result.append(RuntimeCase(name,source,expected,code,dict(budget),'execution step limit' if code==70 else ''))
    case('list_all_short_circuits',forever+predicate+function('return all [0,1] as value satisfy call predicate(value: value)','Bool'),'false\n',0)
    case('list_any_short_circuits',forever+short_true+function('return any [0,1] as value satisfy call predicate(value: value)','Bool'),'true\n',0)
    case('list_none_short_circuits',forever+short_true+function('return none [0,1] as value satisfy call predicate(value: value)','Bool'),'false\n',0)
    case('set_all_evaluates_every_element',forever+predicate+function('return all (a set of Int with [0,1]) as value satisfy call predicate(value: value)','Bool'))
    case('set_any_evaluates_every_element',forever+short_true+function('return any (a set of Int with [0,1]) as value satisfy call predicate(value: value)','Bool'))
    case('count_evaluates_beyond_reached_threshold',forever+short_true+function('return at least 0 of [0,1] as value satisfy call predicate(value: value)','Bool'))
    diverging=function('return call diverging(value: value)','Int','diverging','value of Int')
    case('query_map_completes_before_take_zero',diverging+function('return '+query('[1]','item','then transform each to call diverging(value: item) as value','then take first 0'),'List of Int'))
    case('query_map_empty_skips_callback',diverging+function('let values as List of Int be []\nreturn '+query('values','item','then transform each to call diverging(value: item) as value'),'List of Int'),'[]\n',0)
    right=function('return call source()','List of Int','source')
    case('join_right_evaluated_for_empty_left',right+function('let values as List of Int be []\nreturn '+query('values','left','then join with call source() as right on true into pair'),'List of (Pair of Int and Int)'))
    return result


def data_runtime_cases() -> List[RuntimeCase]:
    """Finite broad/deep tree operations under bounded managed storage."""
    from control_qualification import match
    caps={'RAVA_MAX_STEPS':'1000000','RAVA_MAX_FRAMES':'16',
          'RAVA_MAX_VALUES':'4096','RAVA_MAX_HEAP_BYTES':'262144'}
    many='let leaf be DataNode.StringNode with "leaf"\nlet input be DataTree { root: DataNode.ListNode with ['+', '.join(['leaf']*128)+'] }\nreturn '+match('call compile selector(source: "*")',[
        ('is perfect with selector','yield '+match('call select one(in: input, using: selector)',[
            ('is perfect with value','yield call size(of: [1])'),
            ('is imperfect with issue','yield '+match('issue',[
                ('is SelectionIssue.Missing','yield call size(of: [1])'),
                ('is SelectionIssue.Ambiguous with detail','yield detail.count')]))])),
        ('is imperfect with error','yield call size(of: [1])')])
    cases=[RuntimeCase('selector_ambiguity_128_paths_bounded_storage',function(many,'Nat'),'128\n',0,caps)]
    depth=240
    make=function('return repeat with state be (levels, DataNode.StringNode with "deep")\n  when state.left is 0\n    is true then\n      finish with state.right\n    is false then\n      next with (state.left-1, DataNode.ListNode with [state.right])','DataNode','make tree','levels of Int')
    select=match('call compile selector(source: "'+' > '.join(['*']*depth)+'")',[
        ('is perfect with selector','yield '+match('call select one(in: input, using: selector)',[
            ('is perfect with maybe','yield '+match('maybe',[
                ('is present with node','yield '+match('node',[
                    ('is DataNode.StringNode with value','yield value'),('otherwise','yield "wrong"')])),
                ('is absent','yield "missing"')])),
            ('is imperfect with issue','yield "ambiguous"')])),
        ('is imperfect with issue','yield "invalid"')])
    source=make+function('let input be DataTree { root: call make tree(levels: '+str(depth)+') }\nreturn '+select,'String')
    deepcaps=dict(caps,RAVA_MAX_HEAP_BYTES='1048576',RAVA_MAX_VALUES='8192')
    cases.append(RuntimeCase('selector_deep_iterative_traversal',source,'deep\n',0,deepcaps))
    replace=match('call replace one(in: state.right, using: selector, with: DataNode.StringNode with "changed")',[
        ('is perfect with changed','next with (state.left-1, changed)'),
        ('is imperfect with issue','finish with false')])
    repeated=match('call compile selector(source: "*")',[
        ('is perfect with selector','yield repeat with state be (1000, input)\n  when state.left is 0\n    is true then\n      finish with true\n    is false then\n      '+replace.replace('\n','\n      ')),
        ('is imperfect with issue','yield false')])
    source=function('let input be DataTree { root: DataNode.ListNode with [DataNode.StringNode with "initial"] }\nreturn '+repeated,'Bool')
    cases.append(RuntimeCase('selector_replacement_1000_iterations',source,'true\n',0,dict(caps,RAVA_MAX_HEAP_BYTES='65536',RAVA_MAX_VALUES='256')))
    return cases
