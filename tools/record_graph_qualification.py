#!/usr/bin/env python3
"""Independent native record construction, projection and graph-lifetime tests."""
from __future__ import annotations
import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import random
import sys
import tempfile
import textwrap
from typing import List, Optional, Sequence
from native_qualification import PROFILE_RANK, Qualification, SourceCase, source_case, run_command, SEED
from control_qualification import function, match
from value_qualification import literal

PROFILE = 'm02-record-graph'
PROFILE_RANK.setdefault(PROFILE, 8)


def record(name, fields):
    return f'type {name} has\n' + ''.join(f'  {"and " if index else ""}{field} of {kind}\n' for index,(field,kind) in enumerate(fields))


def instance(name, fields):
    return name + ' { ' + ', '.join(f'{field}: {value}' for field,value in fields) + ' }'


def repeat(initial, body, name='state'):
    return f'repeat with {name} be {initial}\n' + textwrap.indent(body.rstrip()+'\n','  ')


BOX = record('Box',[('value','Int')])
PERSON = record('Person',[('name','String'),('age','Int')])
COUNTER = record('Counter',[('remaining','Int'),('total','Int')])
LEAF = record('Leaf',[('value','Int')])
PAIR = record('Branch',[('left','Leaf'),('right','Leaf')])


def record_cases() -> List[SourceCase]:
    cases=[]
    def good(name,text,output='42\n'):
        cases.append(source_case(name,text,profile=PROFILE,output=output,rules=('R005','R013','R015','R018','R044','R048')))
    def bad(name,text,code):
        cases.append(source_case(name,text,profile=PROFILE,diagnostic=code,rules=('R013','R015','R023','R044')))

    good('record_literal_projection',BOX+function('return Box { value: 42 }.value'))
    good('record_local_projection',BOX+function('let box be Box { value: 42 }\nreturn box.value'))
    good('record_possessive_projection',BOX+function("let box be Box { value: 42 }\nreturn box's value"))
    good('record_grouped_projection',BOX+function('return (Box { value: 42 }).value'))
    good('record_single_parameter_subject',BOX+function('return its value','Int','unwrap','for box of Box')+function('return call unwrap(for: Box { value: 42 })'))
    good('record_their_projection',BOX+function('return their value','Int','unwrap','box of Box')+function('return call unwrap(box: Box { value: 42 })'))
    good('record_explicit_it_projection',BOX+function('return it.value','Int','unwrap','box of Box')+function('return call unwrap(box: Box { value: 42 })'))
    good('record_fields_reordered',PERSON+function('let person be Person { age: 42, name: "Lina" }\nreturn person.age'))
    good('record_unicode_string',PERSON+function('let person be Person { age: 42, name: "ação🙂" }\nreturn person.name','String'),'ação🙂\n')
    good('record_exact_number',record('Measure',[('amount','Number')])+function('let measured be Measure { amount: 0.1 + 0.2 }\nreturn measured.amount','Number'),'0.3\n')
    good('record_bool_and_unit',record('Flag',[('enabled','Bool'),('marker','Unit')])+function('return Flag { enabled: true, marker: () }.enabled','Bool'),'true\n')
    good('record_unit_field',record('Flag',[('marker','Unit')])+function('return Flag { marker: () }.marker','Unit'),'')
    good('record_forward_fields',record('Outer',[('inner','Inner')])+record('Inner',[('value','Int')])+function('return Outer { inner: Inner { value: 42 } }.inner.value'))
    good('record_late_declaration',function('return Box { value: 42 }.value')+BOX)
    good('record_recursive_type_signature',record('Node',[('child','Node')])+function('return node','Node','identity','node of Node')+function('return 42'))
    good('record_mutually_recursive_signatures',record('Left',[('right','Right')])+record('Right',[('left','Left')])+function('return 42'))
    good('record_return_to_caller',BOX+function('return Box { value: 42 }','Box','make')+function('return call make().value'))
    good('record_borrowed_child_return',LEAF+PAIR+function('return branch.right','Leaf','choose','branch of Branch')+function('let leaf be Leaf { value: 42 }\nlet branch be Branch { left: leaf, right: leaf }\nlet chosen be call choose(branch: branch)\nreturn chosen.value'))
    good('record_deep_child_survives_call',LEAF+PAIR+record('Tree',[('branch','Branch')])+function('let leaf be Leaf { value: 42 }\nlet root be Tree { branch: Branch { left: leaf, right: leaf } }\nreturn root.branch.right','Leaf','choose')+function('return call choose().value'))
    good('record_new_value_preserves_original',BOX+function('let original be Box { value: 40 }\nlet changed be Box { value: original.value+2 }\nreturn original.value + changed.value'),'82\n')
    good('record_nested_possessives',LEAF+PAIR+function("let branch be Branch { right: Leaf { value: 42 }, left: Leaf { value: 1 } }\nreturn branch's right's value"))
    good('record_structural_equality',PERSON+function('return Person { name: "Lina", age: 42 } is Person { age: 42, name: "Lina" }','Bool'),'true\n')
    good('record_structural_inequality',PERSON+function('return Person { name: "Lina", age: 42 } != Person { age: 43, name: "Lina" }','Bool'),'true\n')
    good('record_nested_equality',LEAF+PAIR+function('let leaf be Leaf { value: 42 }\nreturn Branch { left: leaf, right: leaf } is Branch { right: Leaf { value: 42 }, left: Leaf { value: 42 } }','Bool'),'true\n')
    good('record_nested_inequality',LEAF+PAIR+function('let leaf be Leaf { value: 42 }\nreturn Branch { left: leaf, right: leaf } is Branch { right: Leaf { value: 41 }, left: leaf }','Bool'),'false\n')
    good('record_normalization_remains_distinct',record('Label',[('text','String')])+function('return Label { text: "é" } is Label { text: "e\\u{301}" }','Bool'),'false\n')
    good('record_pipeline_projection',BOX+function('return take Box { value: 40 }\n  then Box { value: its value+2 }\n  yield its value'))
    good('record_pipeline_changes_type',BOX+function('return take Box { value: 42 }\n  then its value\n  then call as number(value: it)\n  yield it * 0.1','Number'),'4.2\n')
    good('record_match_field_bindings',PERSON+function('return '+match('Person { name: "Lina", age: 42 }',[('has fields (age as years)','yield years')])))
    good('record_match_partial_fields',PERSON+function('return '+match('Person { age: 42, name: "Lina" }',[('has fields (name as label)','yield label')]),'String'),'Lina\n')
    good('record_match_fields_reordered',PERSON+function('return '+match('Person { age: 42, name: "Lina" }',[('has fields (age as years, name as label)','yield years')])))
    good('record_match_guard_falls_through',BOX+function('return '+match('Box { value: 42 }',[('has fields (value as number) where number < 0','yield 0'),('has fields (value as number)','yield number')])))
    good('record_match_guard_selects',BOX+function('return '+match('Box { value: 42 }',[('has fields (value as number) where number > 0','yield number'),('otherwise','yield 0')])))
    good('record_pattern_shadows_outer',BOX+function('let number be 40\nlet found be '+match('Box { value: 2 }',[('has fields (value as number)','yield number')])+'return number+found'))
    good('record_pattern_preserves_subject',BOX+function('return '+match('Box { value: 2 }',[('has fields (value as extra)','yield it+extra')]),'Int','add','value of Int')+function('return call add(value: 40)'))
    good('record_pattern_child_return',LEAF+PAIR+function('return '+match('Branch { left: Leaf { value: 0 }, right: Leaf { value: 42 } }',[('has fields (right as chosen)','yield chosen')]),'Leaf','make')+function('return call make().value'))
    good('record_repeat_counter',COUNTER+function('return '+repeat('Counter { remaining: 100, total: 0 }',match('state.remaining <= 0',[('is true','finish with state.total'),('is false','next with Counter { remaining: state.remaining-1, total: state.total+state.remaining }')]))),'5050\n')
    good('record_repeat_result_graph',BOX+function('let result be '+repeat('Box { value: 0 }',match('state.value == 42',[('is true','finish with state'),('is false','next with Box { value: state.value+1 }')]))+'return result.value'))
    good('record_repeat_returns_child',LEAF+PAIR+function('let result be '+repeat('Branch { left: Leaf { value: 1 }, right: Leaf { value: 42 } }','finish with state.right')+'return result.value'))
    good('record_repeat_retains_shared_children',LEAF+PAIR+record('Counted',[('remaining','Int'),('branch','Branch')])+function('let leaf be Leaf { value: 42 }\nreturn '+repeat('Counted { remaining: 1000, branch: Branch { left: leaf, right: leaf } }',match('state.remaining == 0',[('is true','finish with state.branch.right.value'),('is false','next with Counted { branch: state.branch, remaining: state.remaining-1 }')]))))
    retain=function('return '+match('remaining',[('is 0','yield box.value'),('otherwise','yield call retain(remaining: remaining-1, box: box)')]),'Int','retain','remaining of Int, box of Box')
    good('record_tail_retains_graph',BOX+retain+function('return call retain(remaining: 100000, box: Box { value: 42 })'))
    transform=function('return '+match('box.value',[('is 0','yield 42'),('otherwise','yield call descend(box: Box { value: box.value-1 })')]),'Int','descend','box of Box')
    good('record_tail_replaces_graph',BOX+transform+function('return call descend(box: Box { value: 100000 })'))
    good('record_conditional_merge',BOX+function('let box be when true then Box { value: 42 } otherwise Box { value: 0 }\nreturn box.value'))
    good('record_match_result_merge',BOX+function('let box be '+match('true',[('is true','yield Box { value: 42 }'),('is false','yield Box { value: 0 }')])+'return box.value'))
    good('record_early_return_from_loop',BOX+function('return '+repeat('Box { value: 42 }',match('true',[('is true','return state.value'),('is false','finish with 0')]))))
    good('record_nested_loop_projected_owner',BOX+function('let final be '+repeat('Box { value: 40 }','let inner be '+repeat('Box { value: state.value+2 }','finish with nested','nested')+'finish with inner')+'return final.value'))
    source=BOX+function('return Box { value: 42 }.value')
    good('record_crlf',source.replace('\n','\r\n'))
    good('record_bare_cr',source.replace('\n','\r'))
    good('record_final_newline_optional',source.rstrip())
    good('record_render_root',PERSON+function('return Person { age: 42, name: "Lina" }','Person'),'Person { name: "Lina", age: 42 }\n')

    bad('record_missing_field',PERSON+function('return Person { name: "Lina" }.age'),'E_TYPE')
    bad('record_unknown_field',BOX+function('return Box { value: 42, extra: 1 }.value'),'E_TYPE')
    bad('record_duplicate_field',BOX+function('return Box { value: 1, value: 42 }.value'),'E_TYPE')
    bad('record_wrong_field_type',BOX+function('return Box { value: true }.value'),'E_TYPE')
    bad('record_wrong_nested_type',LEAF+PAIR+function('return Branch { left: Leaf { value: 1 }, right: 42 }.right.value'),'E_TYPE')
    bad('record_empty_constructor',BOX+function('return Box {}.value'),'E_TYPE')
    bad('record_nominal_return_mismatch',BOX+record('Other',[('value','Int')])+function('return Other { value: 42 }','Box'),'E_TYPE')
    bad('record_nominal_argument_mismatch',BOX+record('Other',[('value','Int')])+function('return box.value','Int','unwrap','box of Box')+function('return call unwrap(box: Other { value: 42 })'),'E_TYPE')
    bad('record_nominal_comparison',BOX+record('Other',[('value','Int')])+function('return Box { value: 42 } is Other { value: 42 }','Bool'),'E_TYPE')
    bad('record_order_requires_field',BOX+function('return Box { value: 1 } < Box { value: 2 }','Bool'),'E_TYPE')
    bad('record_projection_missing_field',BOX+function('return Box { value: 42 }.missing'),'E_TYPE')
    bad('record_projection_on_scalar',function('return (42).missing'),'E_TYPE')
    bad('record_scalar_after_projection',BOX+function('return Box { value: 42 }.value.missing'),'E_TYPE')
    bad('record_condition_requires_bool',BOX+function('return when Box { value: 42 } then 42 otherwise 0'),'E_TYPE')
    bad('record_numeric_operation',BOX+function('return Box { value: 42 } + 1'),'E_TYPE')
    bad('record_annotation_mismatch',BOX+function('let box as Int be Box { value: 42 }\nreturn box'),'E_TYPE')
    bad('record_unknown_type',function('return value','Missing','identity','value of Missing'),'E_TYPE')
    bad('record_unknown_field_type',record('Box',[('value','Missing')])+function('return 42'),'E_TYPE')
    bad('record_unknown_constructor',function('return Missing { value: 42 }'),'E_TYPE')
    bad('record_duplicate_declaration',BOX+BOX+function('return 42'),'E_SCOPE')
    bad('record_duplicate_declared_field',record('Box',[('value','Int'),('value','Int')])+function('return 42'),'E_TYPE')
    bad('record_builtin_redefinition',record('Int',[('value','String')])+function('return 42'),'E_SCOPE')
    bad('record_pattern_unknown_field',BOX+function('return '+match('Box { value: 42 }',[('has fields (missing as x)','yield x')])),'E_TYPE')
    bad('record_pattern_duplicate_field',BOX+function('return '+match('Box { value: 42 }',[('has fields (value as x, value as y)','yield x')])),'E_TYPE')
    bad('record_pattern_duplicate_binding',PERSON+function('return '+match('Person { name: "Lina", age: 42 }',[('has fields (name as x, age as x)','yield 42')])),'E_SCOPE')
    bad('record_pattern_on_scalar',function('return '+match('42',[('has fields (value as x)','yield x')])),'E_TYPE')
    bad('record_pattern_scope_escape',BOX+function('let selected be '+match('Box { value: 42 }',[('has fields (value as hidden)','yield hidden')])+'return hidden'),'E_SCOPE')
    bad('record_pattern_guard_needs_bool',BOX+function('return '+match('Box { value: 42 }',[('has fields (value as number) where number','yield number'),('otherwise','yield 0')])),'E_TYPE')
    bad('record_pattern_guard_is_not_coverage',BOX+function('return '+match('Box { value: 42 }',[('has fields (value as number) where number > 0','yield number')])),'E_EXHAUSTIVE')
    bad('record_pattern_unreachable',BOX+function('return '+match('Box { value: 42 }',[('has fields (value as number)','yield number'),('otherwise','yield 0')])),'E_UNREACHABLE')
    bad('record_repeat_state_nominal_mismatch',BOX+record('Other',[('value','Int')])+function('return '+repeat('Box { value: 42 }','next with Other { value: 1 }')),'E_TYPE')
    bad('record_subject_missing',BOX+function('return its value'),'E_SUBJECT')
    bad('record_multiparameter_subject',BOX+function('return its value','Int','unwrap','left of Box, right of Box'),'E_SUBJECT')
    bad('record_field_name_case',record('Box',[('Value','Int')])+function('return 42'),'E_SCOPE')
    bad('record_type_name_case','type box has\n  value of Int\n'+function('return 42'),'E_PARSE')
    bad('record_unclosed_constructor',BOX+function('return Box { value: 42'),'E_PARSE')
    good('record_constructor_trailing_comma',BOX+function('return Box { value: 42, }.value'))
    return cases


@dataclass(frozen=True)
class GeneratedRecord:
    case: SourceCase
    first: int
    second: int
    multiplier: int
    def expected(self):
        return (self.first+self.second)*self.multiplier


def generated_record(rng, index):
    first=rng.randrange(-10**35,10**35);second=rng.randrange(-10**35,10**35);multiplier=rng.randrange(-100,101)
    leaf_fields=[('left',str(first)),('right',str(second))];rng.shuffle(leaf_fields)
    outer_fields=[('leaf',instance('Data',leaf_fields)),('factor',str(multiplier))];rng.shuffle(outer_fields)
    declarations=record('Data',[('left','Int'),('right','Int')])+record('Envelope',[('leaf','Data'),('factor','Int')])
    text=declarations+function('let root be '+instance('Envelope',outer_fields)+'\nreturn (root.leaf.left + root.leaf.right) * root.factor')
    expected=(first+second)*multiplier
    return GeneratedRecord(source_case(f'generated_record_{index:04}',text,profile=PROFILE,output=f'{expected}\n',rules=('R013','R044')),first,second,multiplier)


def diagnostic_cases():
    return [
        ('record_field_type_span',BOX+function('return Box { value: true }.value'),'E_TYPE',b'true'),
        ('record_unknown_field_span',BOX+function('return Box { value: 42 }.missing'),'E_TYPE',b'missing'),
        ('record_unknown_constructor_field_span',BOX+function('return Box { extra: 1, value: 42 }.value'),'E_TYPE',b'extra'),
        ('record_missing_type_span',record('Box',[('value','Missing')])+function('return 42'),'E_TYPE',b'Missing'),
        ('record_duplicate_constructor_field_span',BOX+function('return Box { value: 1, value: 42 }','Box'),'E_TYPE',b'value'),
        ('record_pattern_unknown_field_span',BOX+function('return '+match('Box { value: 42 }',[('has fields (missing as item)','yield item')])),'E_TYPE',b'missing'),
        ('record_nominal_result_span',BOX+record('Other',[('value','Int')])+function('return Other { value: 42 }','Box'),'E_TYPE',b'Other { value: 42 }'),
    ]


def runtime_cases():
    pair=record('Arguments',[('first','Int'),('second','Int')])
    loop=function('return call forever()','Int','forever')
    overflow=function('return 255 + 1','Int','overflow')
    count=COUNTER+function('return '+repeat('Counter { remaining: 100000, total: 0 }',match('state.remaining == 0',[('is true','finish with state.total'),('is false','next with Counter { remaining: state.remaining-1, total: state.total+state.remaining }')])) )
    return [
        ('record_written_second_field_first',pair+loop+overflow+function('return Arguments { second: call forever(), first: call overflow() }','Arguments'),{'RAVA_MAX_BITS':'8','RAVA_MAX_STEPS':'100'},70,'','execution step'),
        ('record_written_first_field_first',pair+loop+overflow+function('return Arguments { first: call overflow(), second: call forever() }','Arguments'),{'RAVA_MAX_BITS':'8','RAVA_MAX_STEPS':'100'},70,'','integer bit length'),
        ('record_state_bounded_100000_iterations',count,{'RAVA_MAX_VALUES':'24','RAVA_MAX_FRAMES':'2','RAVA_MAX_HEAP_BYTES':'8192'},0,'5000050000\n',''),
    ]


class RecordQualification(Qualification):
    def diagnostic_spans(self):
        for name,text,code,token in diagnostic_cases():
            for ending,separator in [('lf','\n'),('crlf','\r\n'),('cr','\r')]:
                data=('# ação 🙂\n'+text).replace('\n',separator).encode()
                source,_=self.new_source(data)
                observed=self.invoke(['check',source,'--json']);problem=self.process_problem(observed,1)
                if not problem:
                    try:
                        result=json.loads(observed.stderr)
                        diagnostic=next(d for d in result['diagnostics'] if d['code']==code)
                        label=next(l for l in diagnostic['labels'] if l['primary'])
                        start=data.rindex(token)
                        if (label['start'],label['end'])!=(start,start+len(token)):problem='diagnostic does not cover the expected original expression'
                        elif diagnostic['source']!=str(source):problem='diagnostic source identity differs'
                    except (ValueError,KeyError,StopIteration,TypeError) as error:problem='missing structured diagnostic: '+str(error)
                self.record(name+'_'+ending,not problem,category='diagnostics',processes=[observed],problem=problem,source=data,rules=('R013','R044','R071'))

    def runtime_boundaries(self):
        for name,text,limits,status,expected,message in runtime_cases():
            data=text.encode();source,executable=self.new_source(data)
            built=self.invoke(['build',source,'-o',executable]);processes=[built];problem=self.process_problem(built)
            if not problem:
                env={k:v for k,v in self.environment.items() if not k.startswith('RAVA_')};env.update(limits)
                result=run_command([executable],cwd=source.parent,environment=env,timeout=self.timeout);processes.append(result)
                problem=self.process_problem(result,status)
                if not problem and result.stdout!=expected:problem='record boundary output differs'
                if not problem and message not in result.stderr:problem='record field execution order or budget differs'
            self.record(name,not problem,category='runtime_graph',processes=processes,problem=problem,source=data,rules=('R005','R013','R048'))

    def record_budgets(self):
        cases=[
            ('record_field_count_limit',record('Large',[(f'field{i}','Int') for i in range(129)])+function('return 42')),
            ('record_type_count_limit',''.join(record('Type'+str(i),[('value','Int')]) for i in range(1025))+function('return 42')),
            ('record_name_limit',record('N'+'a'*256,[('value','Int')])+function('return 42')),
            ('record_field_name_limit',record('Named',[('n'+'a'*256,'Int')])+function('return 42')),
        ]
        for name,text in cases:
            source,_=self.new_source(text.encode());observed=self.invoke(['check',source,'--json'])
            problem=self.diagnostic_problem(observed,'E_LIMIT')
            self.record(name,not problem,category='budgets',processes=[observed],problem=problem,source=text.encode())

    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():raise ValueError('compiler and runtime are required')
        with tempfile.TemporaryDirectory(prefix='rava record graph ') as root:
            self.root=Path(root)
            for case in record_cases():self.source_test(case)
            self.diagnostic_spans()
            self.runtime_boundaries()
            self.record_budgets()
            rng=random.Random(self.seed)
            for index in range(self.generated):self.source_test(generated_record(rng,index).case)
            if self.malformed:self.malformed_tests([case.source for case in record_cases() if case.output is not None])
        result=self.write_report();result['generated_record_cases']=self.generated;result['generated_arithmetic_cases']=0
        self.report.write_text(json.dumps(result,indent=2,ensure_ascii=False)+'\n');return result


def main(arguments:Optional[Sequence[str]]=None):
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--compiler',type=Path,required=True);p.add_argument('--runtime',type=Path,required=True);p.add_argument('--report',type=Path,required=True)
    p.add_argument('--generated',type=int,default=64);p.add_argument('--malformed',type=int,default=256);p.add_argument('--timeout',type=float,default=90);p.add_argument('--seed',type=int,default=SEED)
    args=p.parse_args(arguments)
    if args.generated<0 or args.malformed<0 or args.timeout<=0:p.error('case counts must be non-negative and timeout positive')
    q=RecordQualification(args.compiler,args.runtime,args.report,profile=PROFILE,timeout=args.timeout,seed=args.seed,generated=args.generated,malformed=args.malformed)
    try:result=q.run()
    except (OSError,ValueError) as error:print(str(error),file=sys.stderr);return 2
    print(result['counts']);return 0 if result['success'] else 1

if __name__=='__main__':sys.exit(main())
