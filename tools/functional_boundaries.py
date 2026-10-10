"""Bounded execution and inference cases for complete functional values."""
from dataclasses import dataclass
from typing import Dict, List
from control_qualification import function,match

@dataclass(frozen=True)
class RuntimeCase:
    name: str
    source: str
    environment: Dict[str,str]
    expected: str
    exit_code: int = 0
    message: str = ''


def runtime_cases(iterations: int = 10000) -> List[RuntimeCase]:
    fn='Function(value of Int) ret (Int) requires []'
    cases=[]
    invoke='def invoke(value of Int, using callback of '+fn+') ret Int =\n  return call callback(value: value)\n'
    descend=function('return when value is 0 then 42 otherwise (call invoke(value: value-1, using: function descend))','Int','descend','value of Int')
    cases.append(RuntimeCase('higher_order_tail_frames',invoke+descend+function(f'return call descend(value: {iterations})'),{'RAVA_MAX_FRAMES':'1','RAVA_MAX_VALUES':'48','RAVA_MAX_HEAP_BYTES':'16384'},'42\n'))
    churn=function(f'return repeat with state be ({iterations}, 42)\n  when state.left is 0\n    is true then\n      finish with state.right\n    is false then\n      let kept be state.right\n      let callback be function(value of Int) ret Int =\n        return kept+value\n      let next_value be call callback(value: 0)\n      next with (state.left-1, next_value)')
    cases.append(RuntimeCase('closure_construction_reclaimed_each_iteration',churn,{'RAVA_MAX_FRAMES':'4','RAVA_MAX_VALUES':'64','RAVA_MAX_HEAP_BYTES':'32768'},'42\n'))
    list_count=min(iterations,256)
    traversal=function('let values be ['+', '.join('1' for _ in range(list_count))+']\nreturn repeat with state be (values, 0)\n  when state.left\n    is empty then\n      finish with state.right\n    has first as head and rest as tail then\n      next with (tail, state.right+head)')
    cases.append(RuntimeCase('list_tail_state_keeps_shared_remainder',traversal,{'RAVA_MAX_FRAMES':'2','RAVA_MAX_VALUES':'1600','RAVA_MAX_HEAP_BYTES':'1048576'},f'{list_count}\n'))
    captured_count=min(iterations,100)
    make=function('let discarded be [1, 2, 3, 4, 5, 6, 7, 8]\nlet kept be offset\nlet callback be function(value of Int) ret Int =\n  return kept+value\nreturn callback',fn,'make','offset of Int')
    retained=make+function('let empty as List of ('+fn+') be []\nlet callbacks be repeat with state be ('+str(captured_count)+', empty)\n  when state.left is 0\n    is true then\n      finish with state.right\n    is false then\n      let callback be call make(offset: 40)\n      let next_list be call append(value: callback, to: state.right)\n      next with (state.left-1, next_list)\nreturn when callbacks\n  is empty then\n    yield 0\n  has first as callback and rest as tail then\n    yield call callback(value: 2)')
    cases.append(RuntimeCase('closures_keep_only_referenced_captures',retained,{'RAVA_MAX_FRAMES':'5','RAVA_MAX_VALUES':'1600','RAVA_MAX_HEAP_BYTES':'1048576'},'42\n'))
    empty_loop=function('return repeat with state be 0\n  let callback be function(value of Int) ret Int =\n    return value\n  next with call callback(value: state+1)')
    cases.append(RuntimeCase('functional_loop_obeys_execution_budget',empty_loop,{'RAVA_MAX_STEPS':'300','RAVA_MAX_FRAMES':'4','RAVA_MAX_VALUES':'64'},'',70,'execution step'))
    return cases


def type_budget_cases():
    aliases=''.join(f'alias Type{i} to Type{i+1}\n' for i in range(200))+'alias Type200 to Int\n'+function('return 42')
    nested=function('let item0 be 42\n'+'\n'.join(f'let item{i} be present with item{i-1}' for i in range(1,201))+'\nreturn 42')
    expansion='def expand with any Item(value of Item) ret Int =\n  return call expand(value: [value])\n'+function('return call expand(value: 42)')
    fanout='def main() ret Int =\n  let value0 be 42\n'+''.join(f'  let value{i} be (value{i-1}, value{i-1})\n' for i in range(1,24))+'  return 42\n'
    alias_fanout='alias Type0 to Int\n'+''.join(f'alias Type{i} to Pair of Type{i-1} and Type{i-1}\n' for i in range(1,24))+'def main() ret Int =\n  return 42\n'
    return [('alias_expansion_budget',aliases),('inferred_type_depth_budget',nested),('generic_specialization_budget',expansion),('shared_pair_expansion_budget',fanout),('doubled_alias_expansion_budget',alias_fanout)]
