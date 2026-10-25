"""Source-derived task semantics; fixed expected values and failure categories."""
from __future__ import annotations
from dataclasses import dataclass,asdict
import json
from pathlib import Path
EFFECTS='FileRead,FileWrite,Network,Clock,Random,Console,State,Task'
ALIASES=f'''alias JobResult to Outcome of Int because String
alias Job to Function () ret (JobResult) requires [{EFFECTS}]
alias BatchResult to Outcome of (List of JobResult) because (TaskIssue of (Int,String))
'''
@dataclass(frozen=True)
class Case:
    name:str
    source:str
    output:str|None='true\n'
    diagnostic:str|None=None
    basis:str='R058'
    state:bool=False
    maximum:int=4

def function(name,body,result='Bool',params='using workers of TaskAuthority',effects=EFFECTS):
    return f'def {name}({params}) ret {result}'+(f' requires [{effects}]' if effects else '')+' =\n'+''.join('  '+line+'\n' for line in body.rstrip().splitlines())
def unwrap(expression,success='true',failure='false'):
    return f'when {expression}\n  is perfect with values then\n    yield {success}\n  is imperfect with issue then\n    yield {failure}'
def literal(value):
    return '"'+value.replace('\\','\\\\').replace('"','\\"').replace('\n','\\n')+'"'
def cases():
    out=[]
    def good(name,body,extra='',state=False,maximum=4):
        out.append(Case(name,ALIASES+extra+function('main',body,params='using workers of TaskAuthority'+(', state authority of State' if state else '')),state=state,maximum=maximum))
    def bad(name,body,extra='',diagnostic='TRANSFER',state=True,result='Bool',params=None,effects=EFFECTS):
        if params is None:params='using workers of TaskAuthority'+(', state authority of State' if state else '')
        out.append(Case(name,ALIASES+extra+function('main',body,result,params,effects),None,diagnostic,state=state))
    # One imperfect job still leaves the later jobs admitted under collect-all.
    for n in (0,1,3,9):
        extra=''
        for i in range(n):extra+=function('job'+str(i),'return '+('imperfect with "issue'+str(i)+'"' if i%3==1 else 'perfect with '+str(i)), 'JobResult','','')
        expected='['+', '.join('imperfect with "issue'+str(i)+'"' if i%3==1 else 'perfect with '+str(i) for i in range(n))+']'
        for concurrency in (1,3):
            good(f'collect_{n}_maximum{concurrency}','let jobs as List of Job be ['+', '.join('function job'+str(i) for i in range(n))+']\nlet expected as List of JobResult be '+expected+'\nreturn '+unwrap(f'call run tasks(in: jobs, maximum: {concurrency}, using: workers)','values is expected'),extra)
    for kind,value,expected in [('scalar','42','42'),('unicode',literal('Luanda — ação 🙂'),literal('Luanda — ação 🙂')),('number','0.125','0.125')]:
        ty={'scalar':'Int','unicode':'String','number':'Number'}[kind]
        # Separate typed function signature per concrete result kind.
        source=f'''def main(using workers of TaskAuthority) ret Bool requires [{EFFECTS}] =
  let captured be {value}
  let job be function() ret Outcome of {ty} because String =
    return perfect with captured
  return when call run tasks(in: [job, job], maximum: 2, using: workers)
    is perfect with results then
      let expected as List of (Outcome of {ty} because String) be [perfect with {expected}, perfect with {expected}]
      yield results is expected
    is imperfect with issue then
      yield false
'''
        out.append(Case('capture_'+kind,source))
    good('capture_record','let captured be Payload { first: 19, second: 23 }\nlet job be function() ret JobResult =\n  return perfect with captured.first + captured.second\nreturn '+unwrap('call run tasks(in: [job], maximum: 2, using: workers)','values is [perfect with 42]'),'type Payload has\n  first of Int\n  and second of Int\n')
    good('capture_shared_list','let values be [1, 2, 3]\nlet pair be (values, values)\nlet job be function() ret JobResult =\n  return perfect with call total(in: pair.left) + call total(in: pair.right)\nreturn '+unwrap('call run tasks(in: [job,job], maximum: 2, using: workers)','values is [perfect with 12,perfect with 12]'))
    good('capture_nested_closure','let value be 42\nlet read be function() ret Int =\n  return value\nlet job be function() ret JobResult =\n  return perfect with call read()\nreturn '+unwrap('call run tasks(in: [job], maximum: 1, using: workers)','values is [perfect with 42]'))
    good('generic_job_factory','let left be call make(value: 7)\nlet right be call make(value: 9)\nreturn '+unwrap('call run tasks(in: [left,right], maximum: 2, using: workers)','values is [perfect with 7,perfect with 9]'),f'''def make with any T(value of T) ret Function () ret (Outcome of T because String) requires [] =
  return function() ret Outcome of T because String =
    return perfect with value
''')
    good('Cell_created_inside_job','let job be function() ret JobResult requires [State] =\n  let cell be call new cell(value: 0, using: authority)\n  perform call write cell(to: cell, value: 42)\n  return perfect with call read cell(from: cell)\nreturn '+unwrap('call run tasks(in: [job,job,job], maximum: 3, using: workers)','values is [perfect with 42,perfect with 42,perfect with 42]'),state=True)
    good('parent_Cell_remains_local','let parent be call new cell(value: 99, using: authority)\nlet job be function() ret JobResult requires [State] =\n  let child be call new cell(value: 42, using: authority)\n  return perfect with call read cell(from: child)\nlet batch be call run tasks(in: [job], maximum: 1, using: workers)\nreturn '+unwrap('batch','values is [perfect with 42] and call read cell(from: parent) is 99'),state=True)
    for captured,extra in [
        ('cell',''),
        ('(cell, 7)',''),
        ('[cell]',''),
        ('present with cell',''),
        ('Wrapper {value:cell}','type Wrapper has\n  value of Cell of (Int)\n'),
    ]:
        name='capture_local_'+str(len(out))
        local='let captured'+(' as Option of (Cell of (Int))' if captured.startswith('present') else '')+' be '+captured
        # A same-type equality comparison is forbidden for Cell; use captured value via local forwarding.
        if captured=='cell':read='call read cell(from: captured)'
        elif captured.startswith('('):read='call read cell(from: captured.left)'
        elif captured.startswith('['):read='when captured\n    has first as head and rest as tail then\n      yield call read cell(from: head)\n    is empty then\n      yield 0'
        elif captured.startswith('present'):read='when captured\n    is present with value then\n      yield call read cell(from: value)\n    is absent then\n      yield 0'
        else:read='call read cell(from: captured.value)'
        bad(name,'let cell be call new cell(value: 42, using: authority)\n'+local+'\nlet job be function() ret JobResult requires [State] =\n  let result be '+read+'\n  return perfect with result\nreturn '+unwrap('call run tasks(in:[job], maximum:1, using:workers)'),extra)
    bad('Cell_hidden_in_captured_function','let cell be call new cell(value:42, using:authority)\nlet read be function() ret Int requires [State] =\n  return call read cell(from:cell)\nlet job be function() ret JobResult requires [State] =\n  return perfect with call read()\nreturn '+unwrap('call run tasks(in:[job], maximum:1, using:workers)'))
    bad('Cell_returned_from_job','let job be function() ret Outcome of (Cell of (Int)) because String requires [State] =\n  return perfect with call new cell(value:42, using:authority)\nreturn '+unwrap('call run tasks(in:[job], maximum:1, using:workers)'))
    bad('Cell_returned_in_record','let job be function() ret Outcome of Wrapped because String requires [State] =\n  let cell be call new cell(value:42, using:authority)\n  return perfect with Wrapped {value:cell}\nreturn '+unwrap('call run tasks(in:[job], maximum:1, using:workers)'), 'type Wrapped has\n  value of Cell of (Int)\n')
    bad('missing_task_effect','let jobs as List of Job be []\nreturn '+unwrap('call run tasks(in:jobs, maximum:1, using:workers)'),state=False,diagnostic='E_EFFECT',effects='')
    bad('wrong_callback_arity','let job be function(value of Int) ret JobResult =\n  return perfect with value\nreturn '+unwrap('call run tasks(in:[job], maximum:1, using:workers)'),state=False,diagnostic='E_TYPE')
    bad('wrong_callback_result','let job be function() ret Int =\n  return 42\nreturn '+unwrap('call run tasks(in:[job], maximum:1, using:workers)'),state=False,diagnostic='E_TYPE')
    bad('unconsumed_batch','let jobs as List of Job be []\nlet result be call run tasks(in:jobs, maximum:1, using:workers)\nreturn true',state=False,diagnostic='E_UNCONSUMED_RESULT')
    bad('forged_TaskAuthority','let forged be TaskAuthority {}\nlet jobs as List of Job be []\nreturn '+unwrap('call run tasks(in:jobs, maximum:1, using:forged)'),state=False,diagnostic='E_TYPE')
    for concurrency,case in [(0,'InvalidLimit'),(5,'AdmissionDenied')]:
        for size in (0,1):
            extra=function('one','return perfect with 7','JobResult','','')
            jobs='[]' if size==0 else '[function one]'
            good(f'bound_{concurrency}_{size}', 'let jobs as List of Job be '+jobs+'\nreturn '+unwrap(f'call run tasks(in:jobs, maximum:{concurrency}, using:workers)','false',f'when issue\n      is TaskIssue.{case} then\n        yield true\n      otherwise\n        yield false'),extra)
    good('unrelated_Cell_closure_same_signature', 'let cell be call new cell(value:42, using:authority)\nlet local be function() ret JobResult requires [State] =\n  return perfect with call read cell(from:cell)\nlet safe be function() ret JobResult requires [State] =\n  return perfect with 7\nlet local_result be call local()\nlet local_ok be when local_result\n  is perfect with value then\n    yield value is 42\n  is imperfect with issue then\n    yield false\nreturn '+unwrap('call run tasks(in:[safe], maximum:1, using:workers)','local_ok and values is [perfect with 7]'),state=True)
    for typename,value,projection in [
        ('Text','text"structured content"','call plain text(from: value)'),
        ('Html','html"""<p>structured content</p>"""','call render html(value: value)'),
        ('Json','json"""{"value":42}"""','call render canonical json(value: value)'),
    ]:
        expected={'Text':'structured content','Html':'<p>structured content</p>','Json':'{"value":42}'}[typename]
        source=function('main',f'let source be {value}\nlet job be function() ret Outcome of {typename} because String =\n  return perfect with source\nreturn when call run tasks(in:[job], maximum:1, using:workers)\n  is perfect with values then\n    yield when values\n      has first as head and rest as tail then\n        yield when head\n          is perfect with value then\n            yield ({projection}) is {literal(expected)}\n          is imperfect with issue then\n            yield false\n      is empty then\n        yield false\n  is imperfect with issue then\n    yield false')
        out.append(Case('structured_'+typename,source))
    nested=function('nested','let job be function() ret JobResult =\n  return perfect with 42\nreturn when call run tasks(in:[job], maximum:1, using:workers)\n  is perfect with values then\n    yield when values\n      has first as head and rest as tail then\n        yield head\n      is empty then\n        yield imperfect with "empty"\n  is imperfect with issue then\n    yield imperfect with "admission"','JobResult')
    for limit in (1,3):
        good('nested_saturated_'+str(limit),'let job be function() ret JobResult requires ['+EFFECTS+'] =\n  return call nested(using:workers)\nreturn '+unwrap('call run tasks(in:['+','.join('job' for _ in range(limit))+'], maximum:'+str(limit)+', using:workers)','values is ['+','.join('perfect with 42' for _ in range(limit))+']'),nested,maximum=limit)
    extra=function('first','return perfect with 7','JobResult','','')+function('second','return imperfect with "stop"','JobResult','','')+function('third','return perfect with 9','JobResult','','')
    good('stop_after_observed_imperfect','let report be call run until imperfect(in:[function first,function second,function third], maximum:1, using:workers)\nlet expected as List of (Indexed of (JobResult)) be [Indexed {index:call index(value:0), value:perfect with 7}, Indexed {index:call index(value:1), value:imperfect with "stop"}]\nreturn when report.state\n  is TaskStop.Imperfect with stopping_index then\n    yield stopping_index is call index(value:1) and report.progress.settled is expected and report.progress.unstarted is [call index(value:2)] and (call size(of:report.progress.interrupted)) is 0\n  otherwise\n    yield false',extra)
    good('stop_policy_empty','let jobs as List of Job be []\nlet report be call run until imperfect(in:jobs, maximum:1, using:workers)\nreturn report.state is TaskStop.Completed and (call size(of:report.progress.settled)) is 0 and (call size(of:report.progress.unstarted)) is 0 and (call size(of:report.progress.interrupted)) is 0')
    good('stop_policy_zero','let jobs as List of Job be []\nlet report be call run until imperfect(in:jobs, maximum:0, using:workers)\nreturn report.state is TaskStop.InvalidLimit and (call size(of:report.progress.events)) is 0')
    good('immutable_function_returned','let captured be 42\nlet job be function() ret Outcome of (Function () ret (Int) requires []) because String =\n  let result be function() ret Int =\n    return captured\n  return perfect with result\nreturn when call run tasks(in:[job], maximum:1, using:workers)\n  is perfect with values then\n    yield when values\n      has first as head and rest as tail then\n        yield when head\n          is perfect with function_value then\n            yield (call function_value()) is 42\n          is imperfect with issue then\n            yield false\n      is empty then\n        yield false\n  is imperfect with issue then\n    yield false')
    bad('new_Cell_hidden_in_returned_closure','let job be function() ret Outcome of (Function () ret (Int) requires [State]) because String requires [State] =\n  let cell be call new cell(value:42, using:authority)\n  let result be function() ret Int requires [State] =\n    return call read cell(from:cell)\n  return perfect with result\nreturn '+unwrap('call run tasks(in:[job], maximum:1, using:workers)'))
    return out

if __name__=='__main__':
    path=Path(__file__).with_name('source-cases.json');rows=[asdict(case) for case in cases()];path.write_text(json.dumps(rows,ensure_ascii=False,indent=2)+'\n');print(len(rows),'fixed source cases prepared')
