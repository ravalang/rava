#!/usr/bin/env python3
"""Source-to-native qualification for nominal records and retained field graphs."""
from __future__ import annotations
import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import random
import sys
import tempfile
from typing import List, Optional, Sequence, Tuple
from native_qualification import PROFILE_RANK, Qualification, SourceCase, SEED, source_case, run_command
from control_qualification import function, match

PROFILE = 'm02-records'
PROFILE_RANK.setdefault(PROFILE, 6)
ITEM = 'type Item has\n  value of Int\n  and label of String\n'
POINT = 'type Point has\n  x of Int\n  and y of Int\n'
COUNTER = '''type Counter has
  remaining of Int
  and total of Int

def sum down(from count of Int) ret Int =
  let result be repeat with state be Counter { remaining: count, total: 0 }
    when state.remaining <= 0
      is true then
        finish with state.total
      is false then
        next with Counter { remaining: state.remaining - 1, total: state.total + state.remaining }
  return result
'''


def record_cases() -> List[SourceCase]:
    cases = []
    def good(name, text, output='42\n'):
        cases.append(source_case(name,text,profile=PROFILE,output=output,rules=('R013','R015','R023','R044','R048')))
    def bad(name, text, code='E_TYPE'):
        cases.append(source_case(name,text,profile=PROFILE,diagnostic=code,rules=('R013','R015','R023','R044')))
    good('record_render',ITEM+function('return Item { label: "Lina", value: 42 }','Item'),'Item { value: 42, label: "Lina" }\n')
    good('record_projection',ITEM+function('return Item { value: 42, label: "x" }.value'))
    for i,spelling in enumerate(['item.value',"item's value",'its value','their value','(item).value']):
        good(f'record_projection_spelling_{i}',ITEM+function('return '+spelling,'Int','read','item of Item')+function('return call read(item: Item { label: "x", value: 42 })'))
    good('record_projection_precedence',POINT+function('let point be Point { x: 4, y: 2 }\nreturn point.x * 10 + point.y'))
    good('record_call_projection',ITEM+function('return Item { value: 42, label: "x" }','Item','make')+function('return call make().value'))
    good('record_returned_string_child',ITEM+function('let item be Item { label: "Olá🙂", value: 42 }\nreturn item.label','String','label')+function('return call label()','String'),'Olá🙂\n')
    good('record_immutable_original',ITEM+function('let first be Item { value: 40, label: "original" }\nlet second be Item { label: first.label, value: first.value + 2 }\nreturn when first.value is 40 then second.value otherwise 0'))
    nested='type Inner has\n  value of Int\ntype Outer has\n  inner of Inner\n'
    good('record_nested_projection',nested+function('return Outer { inner: Inner { value: 42 } }.inner.value'))
    forward='type Outer has\n  inner of Inner\ntype Inner has\n  value of Int\n'
    good('record_forward_layout',forward+function('return Outer { inner: Inner { value: 42 } }.inner.value'))
    twins='type Leaf has\n  value of Int\ntype Twins has\n  left of Leaf\n  and right of Leaf\n'
    good('record_shared_child_return',twins+function('let leaf be Leaf { value: 21 }\nreturn Twins { left: leaf, right: leaf }','Twins','make')+function('let twins be call make()\nreturn twins.left.value + twins.right.value'))
    good('record_equality',ITEM+function('return Item { value: 42, label: "é" } is Item { label: "é", value: 42 }','Bool'),'true\n')
    good('record_inequality',POINT+function('return Point { x: 1, y: 2 } is not Point { x: 1, y: 3 }','Bool'),'true\n')
    exact='type Exact has\n  value of Number\n  and flag of Bool\n  and empty of Unit\n'
    good('record_exact_number_equality',exact+function('return Exact { value: 0.1 + 0.2, flag: true, empty: () } is Exact { empty: (), flag: true, value: 0.3 }','Bool'),'true\n')
    good('record_exact_render',exact+function('return Exact { flag: true, empty: (), value: 0.25 }','Exact'),'Exact { value: 1/4, flag: true, empty: () }\n')
    good('record_unicode_equality',ITEM+function('return Item { value: 1, label: "é" } is Item { value: 1, label: "e\\u{301}" }','Bool'),'false\n')
    good('record_field_pattern',POINT+function('return '+match('Point { x: 40, y: 2 }',[('has fields (x as x, y as y)','yield x + y')])) )
    good('record_guarded_fields',POINT+function('return '+match('Point { x: 40, y: 2 }',[('has fields (x as x) where x < 0','yield 0'),('has fields (x as x, y as y)','yield x + y')])) )
    good('record_field_scope_restore',ITEM+function('let value be 40\nlet n be '+match('Item { value: 2, label: "x" }',[('has fields (value as value)','yield value')])+'return value+n'))
    good('record_pattern_subject',POINT+function('return '+match('it',[('has fields (x as value)','yield its y + value')]),'Int','read','point of Point')+function('return call read(point: Point { x: 40, y: 2 })'))
    good('record_pipeline_projection',ITEM+function('return take Item { value: 40, label: "x" }\n  then Item { value: its value + 2, label: their label }\n  yield its value'))
    good('record_pipeline_type_change',ITEM+function('return take 40\n  then Item { value: it + 2, label: "x" }\n  yield its value'))
    good('record_counter',COUNTER+function('return call sum down(from: 10000)'),'50005000\n')
    good('record_zero_iteration',COUNTER+function('return call sum down(from: 0)'),'0\n')
    good('record_negative_initial',COUNTER+function('return call sum down(from: -5)'),'0\n')
    tail=ITEM+function('return '+match('its value',[('is 0','yield it'),('otherwise','yield call countdown(item: Item { value: its value - 1, label: its label })')]),'Item','countdown','item of Item')
    good('record_tail_retention',tail+function('return call countdown(item: Item { value: 10000, label: "kept" })','Item'),'Item { value: 0, label: "kept" }\n')
    select=POINT+function('return when value then Point { x: 40, y: 2 } otherwise Point { x: 0, y: 0 }','Point','choose','value of Bool')
    good('record_conditional_return',select+function('let point be call choose(value: true)\nreturn point.x + point.y'))
    good('record_nested_repeat',POINT+function('let outer be repeat with state be Point { x: 40, y: 2 }\n  let inner be repeat with child be state\n    finish with child\n  finish with inner\nreturn outer.x + outer.y'))
    source=POINT+function('return Point { x: 40, y: 2 }.x + 2')
    good('record_crlf',source.replace('\n','\r\n'))
    good('record_bare_cr',source.replace('\n','\r'))
    good('record_final_newline_optional',source.rstrip())
    good('record_multiline_constructor',POINT+function('let point be Point {\n  y: 2,\n  x: 40\n}\nreturn point.x + point.y'))
    for name,value in [('missing','Item { value: 42 }'),('empty','Item {}'),('unknown','Item { label: "x", value: 42, extra: 1 }'),('duplicate','Item { label: "x", value: 42, value: 1 }'),('wrong_type','Item { label: "x", value: false }')]:
        bad('record_'+name,ITEM+function('return '+value,'Item'))
    bad('record_unknown_type',function('return Missing { value: 42 }'))
    bad('record_unknown_field',ITEM+function('let item be Item { value: 42, label: "x" }\nreturn item.missing'))
    bad('record_scalar_projection',function('return true.value'))
    bad('record_nominal_mismatch','type First has\n  value of Int\ntype Second has\n  value of Int\n'+function('return Second { value: 42 }','First'))
    bad('record_order_requires_key',POINT+function('return Point { x: 1, y: 2 } < Point { x: 2, y: 1 }','Bool'))
    bad('record_duplicate_declaration',ITEM+ITEM+function('return 42'),'E_SCOPE')
    bad('record_duplicate_field_declaration','type Point has\n  x of Int\n  and x of Int\n'+function('return 42'))
    bad('record_unknown_field_type','type Point has\n  x of Missing\n'+function('return 42'))
    bad('record_reserved_type_name','type Int has\n  value of Bool\n'+function('return 42'),'E_SCOPE')
    for name,pattern,body,code in [
        ('field_missing','has fields (missing as x)','yield x','E_TYPE'),
        ('field_duplicate','has fields (x as x, x as y)','yield x','E_TYPE'),
        ('binding_duplicate','has fields (x as x, y as x)','yield x','E_SCOPE'),
        ('binding_redeclared','has fields (x as x)','let x be 2\nyield x','E_SCOPE'),
        ('guard_coverage','has fields (x as x) where true','yield x','E_EXHAUSTIVE'),
    ]: bad('record_pattern_'+name,POINT+function('return '+match('Point { x: 42, y: 0 }',[(pattern,body)])),code)
    bad('record_pattern_scope_escape',POINT+function('let value be '+match('Point { x: 42, y: 0 }',[('has fields (x as x)','yield x')])+'return x'),'E_SCOPE')
    good('record_constructor_trailing_comma',POINT+function('return Point { x: 40, y: 2, }.x + 2'))
    bad('record_malformed_projection',POINT+function('return Point { x: 1, y: 2 }.'),'E_SCOPE')
    return cases


@dataclass(frozen=True)
class GeneratedRecord:
    case: SourceCase
    fields: Tuple[Tuple[str,int], ...]
    coefficients: Tuple[Tuple[str,int], ...]
    bias: int
    def expected(self):
        mapping=dict(self.fields)
        return sum(mapping[name]*weight for name,weight in self.coefficients)+self.bias


def generated_record(rng: random.Random,index: int)->GeneratedRecord:
    fields=tuple((f'field{i}',rng.randrange(-100000,100001)) for i in range(rng.randrange(1,9)))
    coefficients=tuple((name,rng.randrange(-20,21)) for name,_ in fields)
    bias=rng.randrange(-1000,1001)
    shuffled=list(fields);rng.shuffle(shuffled)
    definitions='type Data has\n'+''.join(f'  {"and " if index else ""}{name} of Int\n' for index,(name,_) in enumerate(fields))+'type Envelope has\n  content of Data\n  and bias of Int\n'
    construct='Data { '+', '.join(f'{name}: {value}' for name,value in shuffled)+' }'
    formula=' + '.join(f'(envelope.content.{name} * ({weight}))' for name,weight in coefficients)+' + envelope.bias'
    text=definitions+function(f'let data be {construct}\nlet envelope be Envelope {{ bias: {bias}, content: data }}\nreturn {formula}')
    expected=sum(dict(fields)[name]*weight for name,weight in coefficients)+bias
    return GeneratedRecord(source_case(f'generated_record_{index:04}',text,profile=PROFILE,output=f'{expected}\n',rules=('R005','R013','R044')),fields,coefficients,bias)


class RecordQualification(Qualification):
    def record_boundaries(self):
        tail=next(c for c in record_cases() if c.name=='record_tail_retention')
        cases=[
            ('record_repeat_storage',COUNTER+function('return call sum down(from: 100000)'),{'RAVA_MAX_FRAMES':'2','RAVA_MAX_VALUES':'24','RAVA_MAX_HEAP_BYTES':'8192'},0,'5000050000\n',''),
            ('record_tail_storage',tail.source.decode(),{'RAVA_MAX_FRAMES':'1','RAVA_MAX_VALUES':'16','RAVA_MAX_HEAP_BYTES':'4096'},0,tail.output,''),
            ('record_allocation_limit',POINT+function('return Point { x: 1, y: 2 }','Point'),{'RAVA_MAX_VALUES':'2'},70,'','live integer value'),
        ]
        effects='def forever() ret Int =\n  return call forever()\ndef bit limit() ret Int =\n  return 255 + 1\n'
        for name,fields,message in [('written_y_first','y: call forever(), x: call bit limit()','execution step'),('written_x_first','x: call bit limit(), y: call forever()','integer bit length')]:
            cases.append(('record_order_'+name,POINT+effects+function('return Point { '+fields+' }','Point'),{'RAVA_MAX_STEPS':'100','RAVA_MAX_BITS':'8'},70,'',message))
        for name,text,limits,status,output,message in cases:
            source,exe=self.new_source(text.encode());built=self.invoke(['build',source,'-o',exe]);processes=[built]
            problem=self.process_problem(built)
            if not problem:
                env={k:v for k,v in self.environment.items() if not k.startswith('RAVA_')};env.update(limits)
                result=run_command([exe],cwd=source.parent,environment=env,timeout=self.timeout);processes.append(result)
                problem=self.process_problem(result,status)
                if not problem and (result.stdout!=output or message not in result.stderr):problem='record value, evaluation order, or limit differs'
            self.record(name,not problem,category='record_runtime',processes=processes,problem=problem,source=text.encode())

    def record_diagnostics(self):
        text=ITEM+function('let item be Item { value: 42, label: "x" }\nreturn item.missing')
        for name,ending in [('lf','\n'),('crlf','\r\n'),('cr','\r')]:
            data=('# ação🙂\n'+text).replace('\n',ending).encode();source,_=self.new_source(data)
            result=self.invoke(['check',source,'--json']);problem=self.process_problem(result,1)
            if not problem:
                try:
                    report=json.loads(result.stderr);diag=next(d for d in report['diagnostics'] if d['code']=='E_TYPE');label=next(l for l in diag['labels'] if l['primary'])
                    if (label['start'],label['end'])!=(data.index(b'missing'),data.index(b'missing')+7):problem='field diagnostic source span differs'
                    if diag['rule']!='R044':problem='field diagnostic rule differs'
                except (ValueError,KeyError,StopIteration,TypeError) as error:problem='invalid JSON diagnostic: '+str(error)
            self.record('record_field_span_'+name,not problem,category='diagnostics',processes=[result],problem=problem,source=data)
        source,_=self.new_source((POINT+function('return Point { x: 1, y: 2 }','Point')).encode())
        result=self.invoke(['explain',source,'--json']);problem=self.process_problem(result)
        if not problem:
            try:
                report=json.loads(result.stdout)
                if report['records'][0]['name']!='Point' or [f['name'] for f in report['records'][0]['fields']]!=['x','y'] or report['functions'][0]['result_type']!='Point':problem='explanation lost nominal field identities'
            except (ValueError,KeyError,TypeError,IndexError) as error:problem=str(error)
        self.record('record_explanation_layout',not problem,category='explanation',processes=[result],problem=problem)

    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():raise ValueError('compiler and runtime artifacts are required')
        with tempfile.TemporaryDirectory(prefix='rava records ') as root:
            self.root=Path(root)
            for case in record_cases():self.source_test(case)
            self.record_boundaries();self.record_diagnostics()
            rng=random.Random(self.seed)
            for i in range(self.generated):self.source_test(generated_record(rng,i).case)
            if self.malformed:self.malformed_tests([c.source for c in record_cases() if c.output is not None])
        report=self.write_report();report['generated_record_cases']=self.generated;report['generated_arithmetic_cases']=0
        self.report.write_text(json.dumps(report,indent=2,ensure_ascii=False)+'\n',encoding='utf-8');return report


def main(arguments:Optional[Sequence[str]]=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--compiler',type=Path,required=True);parser.add_argument('--runtime',type=Path,required=True);parser.add_argument('--report',type=Path,required=True)
    parser.add_argument('--generated',type=int,default=128);parser.add_argument('--malformed',type=int,default=512);parser.add_argument('--seed',type=int,default=SEED);parser.add_argument('--timeout',type=float,default=90)
    args=parser.parse_args(arguments)
    if args.generated<0 or args.malformed<0 or args.timeout<=0:parser.error('positive timeout and non-negative case counts required')
    q=RecordQualification(args.compiler,args.runtime,args.report,profile=PROFILE,timeout=args.timeout,seed=args.seed,generated=args.generated,malformed=args.malformed)
    try:report=q.run()
    except (OSError,ValueError) as error:print(str(error),file=sys.stderr);return 2
    print(report['counts']);return 0 if report['success'] else 1

if __name__=='__main__':sys.exit(main())
