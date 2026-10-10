#!/usr/bin/env python3
"""Native variant values, case dispatch and shared-payload qualification."""
from __future__ import annotations
import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import random
import sys
import tempfile
from typing import List, Optional, Sequence
from native_qualification import PROFILE_RANK, Qualification, SourceCase, SEED, source_case, run_command
from control_qualification import function, match
from record_graph_qualification import record, repeat
from value_qualification import literal

PROFILE='m02-variants'
PROFILE_RANK.setdefault(PROFILE,9)
CHOICE='type Choice is either\n  Value with Int\n  or Missing\n  or Failed with String\n'
ENUM='type Status is either\n  Waiting\n  or Ready\n  or Complete\n'

def variant(name,cases):
    return f'type {name} is either\n'+''.join('  '+('or ' if i else '')+case+(' with '+payload if payload else '')+'\n' for i,(case,payload) in enumerate(cases))

def variant_cases() -> List[SourceCase]:
    cases=[]
    def good(name,text,expected='42\n'):
        cases.append(source_case(name,text,profile=PROFILE,output=expected,rules=('R013','R015','R023','R024')))
    def bad(name,text,code):
        cases.append(source_case(name,text,profile=PROFILE,diagnostic=code,rules=('R013','R023')))
    good('variant_nullary_render',ENUM+function('return Ready','Status'),'Status.Ready\n')
    good('variant_payload_render',CHOICE+function('return Value with 42','Choice'),'Choice.Value(42)\n')
    good('variant_string_render',CHOICE+function('return Failed with "ação🙂\\n"','Choice'),'Choice.Failed("ação🙂\\n")\n')
    for ty,value,output in [('Int','42','42\n'),('Number','0.1+0.2','3/10\n'),('String','"Lina🙂"','Lina🙂\n'),('Bool','true','true\n'),('Unit','()','')]:
        decl=variant('Wrapped',[('Wrap',ty)])
        unwrap=function('return '+match('value',[('is Wrap with payload','yield payload')]),ty,'unwrap','value of Wrapped')
        good('variant_payload_'+ty.lower(),decl+unwrap+function('return call unwrap(value: Wrap with '+value+')',ty),output)
    wide=variant('Wide',[(f'Case{i}', 'Int') for i in range(128)])
    inspect=function('return '+match('value',[(f'is Case{i} with payload',f'yield payload+{i}') for i in range(128)]),'Int','inspect','value of Wide')
    good('variant_full_128_case_dispatch',wide+inspect+function('return call inspect(value: Case127 with 42)'),'169\n')
    dispatch=function('return '+match('result',[('is Value with value','yield value'),('is Missing','yield 0'),('is Failed with reason','yield -1')]),'Int','inspect','result of Choice')
    for ctor,out in [('Value with 42','42\n'),('Missing','0\n'),('Failed with "offline"','-1\n')]:
        good('variant_dispatch_'+ctor.split()[0].lower(),CHOICE+dispatch+function('return call inspect(result: '+ctor+')'),out)
    good('variant_qualified_cases',CHOICE+function('return '+match('Choice.Value with 42',[('is Choice.Value with payload','yield payload'),('is Choice.Missing','yield 0'),('is Choice.Failed with reason','yield -1')])))
    good('variant_guard_fallback',CHOICE+function('return '+match('Value with -42',[('is Value with number where number > 0','yield number'),('is Value with number','yield -number'),('otherwise','yield 0')])))
    good('variant_guard_selected',CHOICE+function('return '+match('Value with 42',[('is Value with number where number > 0','yield number'),('otherwise','yield 0')])))
    forever=function('return call forever()','Bool','forever')
    good('variant_guard_skips_other_case',CHOICE+forever+function('return '+match('Missing',[('is Value with number where call forever()','yield number'),('otherwise','yield 42')])))
    good('variant_payload_binding_shadows_outer',CHOICE+function('let number be 40\nlet selected be '+match('Value with 2',[('is Value with number','yield number'),('otherwise','yield 0')])+'return selected+number'))
    good('variant_match_preserves_subject',CHOICE+function('return '+match('Value with 2',[('is Value with extra','yield it+extra'),('otherwise','yield 0')]),'Int','inspect','value of Int')+function('return call inspect(value: 40)'))
    good('variant_constructor_is_ordinary_value',CHOICE+function('let result be Failed with "offline"\nreturn 42'))
    good('variant_pipeline_consumes_situation',CHOICE+dispatch+function('return take Failed with "offline"\n  then call inspect(result: it)\n  yield it+43'))
    good('variant_pipeline_returns_early',CHOICE+function('return take Missing\n  then when it\n    is Missing then\n      return 42\n    otherwise\n      yield 0\n  yield it+999'))
    for expr,out in [('(Value with 42) == (Value with 42)','true\n'),('(Value with 42) != (Value with 41)','true\n'),('(Value with 42) == Missing','false\n'),('Missing == Missing','true\n'),('(Failed with "é") == (Failed with "e\\u{301}")','false\n')]:
        good('variant_equality_'+str(len(cases)),CHOICE+function('return '+expr,'Bool'),out)
    for a in range(3):
        for b in range(3):
            names=['Waiting','Ready','Complete']; good(f'variant_enum_order_{a}_{b}',ENUM+function(f'return {names[a]} < {names[b]}','Bool'),str(a<b).lower()+'\n')
    shared=variant('First',[('Shared','Int')])+variant('Second',[('Shared','String')])
    good('variant_disambiguated_names',shared+function('return '+match('First.Shared with 42',[('is First.Shared with value','yield value')])))
    good('variant_constructor_nested',variant('Inner',[('Inside','Int')])+variant('Outer',[('Outside','Inner')])+function('return '+match('Outside with Inside with 42',[('is Outside with inner','yield '+match('inner',[('is Inside with value','yield value')]))])))
    boxed=record('Box',[('value','Choice')])
    good('variant_record_field',CHOICE+boxed+dispatch+function('let boxed be Box { value: Value with 42 }\nreturn call inspect(result: boxed.value)'))
    good('variant_record_equality',CHOICE+boxed+function('return Box { value: Value with 42 } is Box { value: Value with 42 }','Bool'),'true\n')
    leaf=record('Customer',[('name','String'),('points','Int')])+variant('Lookup',[('Found','Customer'),('Missing',None)])
    good('variant_nested_record_payload',leaf+function('return '+match('Found with Customer { name: "Lina", points: 42 }',[('is Found with customer','yield customer.points'),('is Missing','yield 0')])))
    choose=function('return '+match('value',[('is Found with customer','yield customer'),('is Missing','yield Customer { name: "none", points: 0 }')]),'Customer','choose','value of Lookup')
    good('variant_projected_record_survives_return',leaf+choose+function('return call choose(value: Found with Customer { name: "Lina", points: 42 }).points'))
    good('variant_state_changes_case',CHOICE+function('return '+repeat('Value with 1000',match('state',[('is Value with value','next with when value == 0 then Missing otherwise (Value with value-1)'),('is Missing','finish with 42'),('is Failed with reason','finish with 0')]))))
    countdown=function('return '+match('state',[('is Value with count','yield when count == 0 then 42 otherwise (call countdown(state: Value with count-1))'),('otherwise','yield 0')]),'Int','countdown','state of Choice')
    good('variant_tail_payload_replacement',CHOICE+countdown+function('return call countdown(state: Value with 100000)'))
    good('variant_match_result_retained',CHOICE+dispatch+function('let result be '+match('true',[('is true','yield Value with 42'),('is false','yield Missing')])+'return call inspect(result: result)'))
    for name in ['variant-tree','variant-lookup']:
        path=Path(__file__).resolve().parent.parent/'examples/native'/f'{name}.rava'
        good(name.replace('-','_'),path.read_text(),'7\n' if name.endswith('tree') else 'Lina\n')
    for nl,name in [('\r\n','crlf'),('\r','cr')]:good('variant_'+name,(CHOICE+dispatch+function('return call inspect(result: Value with 42)')).replace('\n',nl))
    good('variant_no_final_newline',(CHOICE+dispatch+function('return call inspect(result: Value with 42)')).rstrip())
    good('variant_forward_declaration',function('return Value with 42','Choice')+CHOICE,'Choice.Value(42)\n')
    good('variant_unit_and_nullary',variant('Marker',[('Empty',None),('Full','Unit')])+function('return Full with ()','Marker'),'Marker.Full(())\n')

    for name,expression,code in [
        ('missing_payload','Value','E_TYPE'),('extra_payload','Missing with 42','E_TYPE'),('wrong_payload','Value with true','E_TYPE'),
        ('unknown_case','Unknown','E_SCOPE'),('unknown_qualified_case','Choice.Unknown','E_SCOPE'),('wrong_field_form','Choice {}','E_TYPE'),
    ]:bad('variant_'+name,CHOICE+function('return '+expression,'Choice'),code)
    bad('variant_ambiguous_constructor',shared+function('return Shared with 42','First'),'E_AMBIGUOUS_CONSTRUCTOR')
    bad('variant_ambiguous_pattern',shared+function('return '+match('First.Shared with 42',[('is Shared with value','yield value')])),'E_AMBIGUOUS_CONSTRUCTOR')
    bad('variant_duplicate_type',CHOICE+CHOICE+function('return 42'),'E_SCOPE')
    bad('variant_record_type_collision',CHOICE+record('Choice',[('value','Int')])+function('return 42'),'E_SCOPE')
    bad('variant_duplicate_case',variant('Choice',[('Same',None),('Same','Int')])+function('return 42'),'E_SCOPE')
    bad('variant_unknown_payload_type',variant('Choice',[('Item','Unknown')])+function('return 42'),'E_TYPE')
    bad('variant_reserved_type',variant('Int',[('Item',None)])+function('return 42'),'E_SCOPE')
    bad('variant_nonbool_condition',CHOICE+function('return when Missing then 42 otherwise 0'),'E_TYPE')
    bad('variant_ordered_payload_type',CHOICE+function('return Missing < Missing','Bool'),'E_TYPE')
    bad('variant_arithmetic',CHOICE+function('return Missing+1'),'E_TYPE')
    bad('variant_nominal_mismatch',CHOICE+ENUM+function('return Ready','Choice'),'E_TYPE')
    bad('variant_mixed_comparison',CHOICE+ENUM+function('return Missing is Ready','Bool'),'E_TYPE')
    bad('variant_direct_payload_projection',CHOICE+function('return (Value with 42).value'),'E_TYPE')
    bad('variant_binding_escapes',CHOICE+function('let chosen be '+match('Value with 42',[('is Value with payload','yield payload'),('otherwise','yield 0')])+'return payload'),'E_SCOPE')
    for name,arms,code in [
        ('incomplete',[('is Value with n','yield n'),('is Missing','yield 0')],'E_EXHAUSTIVE'),
        ('guarded_incomplete',[('is Value with n where n>0','yield n'),('is Missing','yield 0'),('is Failed with reason','yield 0')],'E_EXHAUSTIVE'),
        ('duplicate_arm',[('is Missing','yield 0'),('is Choice.Missing','yield 1'),('otherwise','yield 42')],'E_UNREACHABLE'),
        ('wrong_guard',[('is Value with n where n','yield n'),('otherwise','yield 0')],'E_TYPE'),
        ('missing_binding',[('is Value','yield 42'),('otherwise','yield 0')],'E_TYPE'),
        ('extra_binding',[('is Missing with n','yield n'),('otherwise','yield 0')],'E_TYPE'),
        ('no_arm_completion',[('is Value with n','let local be n'),('otherwise','yield 0')],'E_MISSING_RETURN'),
    ]:bad('variant_'+name,CHOICE+function('return '+match('Value with 42',arms)),code)
    bad('variant_case_type_mismatch',CHOICE+ENUM+function('return '+match('Missing',[('is Ready','yield 42'),('otherwise','yield 0')])),'E_TYPE')
    bad('variant_spaced_qualification',CHOICE+function('return Choice . Missing','Choice'),'E_PARSE')
    bad('variant_payload_requires_grouping',CHOICE+function('return Missing == Value with 42','Bool'),'E_PARSE')
    bad('variant_duplicate_or','type Bad is either\n  One\n  or or Two\n'+function('return 42'),'E_PARSE')
    bad('variant_empty_declaration','type Bad is either\n'+function('return 42'),'E_PARSE')
    bad('variant_missing_or','type Bad is either\n  One\n  Two\n'+function('return 42'),'E_PARSE')
    return cases

@dataclass(frozen=True)
class GeneratedVariant:
    case:SourceCase
    selected:int
    value:int
    first:int
    second:int
    fallback:int
    def expected(self):return self.value*self.first+3 if self.selected==0 else self.value*self.second-5 if self.selected==1 else self.fallback

def generated_variant(rng,index):
    selected=rng.randrange(3);value=rng.randrange(-10**30,10**30);first=rng.randrange(-20,21);second=rng.randrange(-20,21);fallback=rng.randrange(-100,101)
    defs=variant('Signal',[('First','Int'),('Second','Int'),('Idle',None)])
    arms=[('is First with payload',f'yield payload * ({first}) + 3'),('is Second with payload',f'yield payload * ({second}) - 5'),('is Idle',f'yield {fallback}')]
    rng.shuffle(arms)
    dispatch=function('return '+match('value',arms),'Int','evaluate','value of Signal')
    ctor=['First with '+str(value),'Second with '+str(value),'Idle'][selected]
    source=defs+dispatch+function('return call evaluate(value: '+ctor+')')
    expected=value*first+3 if selected==0 else value*second-5 if selected==1 else fallback
    return GeneratedVariant(source_case(f'generated_variant_{index:04}',source,profile=PROFILE,output=f'{expected}\n',rules=('R013','R023')),selected,value,first,second,fallback)

class VariantQualification(Qualification):
    def diagnostics(self):
        cases=[('payload',CHOICE+function('return Value with true','Choice'),'E_TYPE',b'true'),('constructor',CHOICE+function('return Unknown','Choice'),'E_SCOPE',b'Unknown'),('binding',CHOICE+function('return '+match('Missing',[('is Value','yield 42'),('otherwise','yield 0')])),'E_TYPE',b'Value')]
        for name,text,code,token in cases:
            for ending,nl in [('lf','\n'),('crlf','\r\n'),('cr','\r')]:
                source=('# ação🙂\n'+text).replace('\n',nl).encode();path,_=self.new_source(source);result=self.invoke(['check',path,'--json']);problem=self.process_problem(result,1)
                if not problem:
                    try:
                        diagnostic=next(d for d in json.loads(result.stderr)['diagnostics'] if d['code']==code);label=next(l for l in diagnostic['labels'] if l['primary']);start=source.rindex(token)
                        if (label['start'],label['end'])!=(start,start+len(token)):problem='diagnostic span differs from original source token'
                    except (ValueError,KeyError,StopIteration,TypeError) as error:problem=str(error)
                self.record('variant_span_'+name+'_'+ending,not problem,category='diagnostics',processes=[result],problem=problem,source=source)
    def bounds(self):
        sources=[('case_limit',variant('Large',[(f'Case{i}',None) for i in range(129)])),('type_limit',''.join(variant(f'Type{i}',[(f'Case{i}',None)]) for i in range(1025))),('case_name_limit',variant('Long',[('A'*257,None)]))]
        for name,text in sources:
            source=(text+function('return 42')).encode();path,_=self.new_source(source);result=self.invoke(['check',path,'--json']);problem=self.diagnostic_problem(result,'E_LIMIT')
            self.record('variant_'+name,not problem,category='bounds',processes=[result],problem=problem,source=source)
    def runtime_bounds(self):
        text=CHOICE+function('return '+repeat('Value with 100000',match('state',[('is Value with count','next with when count == 0 then Missing otherwise (Value with count-1)'),('is Missing','finish with 42'),('is Failed with reason','finish with 0')])) )
        source=text.encode();path,executable=self.new_source(source);built=self.invoke(['build',path,'-o',executable]);processes=[built];problem=self.process_problem(built)
        if not problem:
            env={k:v for k,v in self.environment.items() if not k.startswith('RAVA_')};env.update({'RAVA_MAX_VALUES':'24','RAVA_MAX_FRAMES':'2','RAVA_MAX_HEAP_BYTES':'8192'})
            result=run_command([executable],environment=env,timeout=self.timeout);processes.append(result);problem=self.process_problem(result)
            if not problem and result.stdout!='42\n':problem='bounded variant state produced a different result'
        self.record('variant_state_100000_bounded',not problem,category='runtime',processes=processes,problem=problem,source=source)
    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():raise ValueError('compiler and static runtime are required')
        with tempfile.TemporaryDirectory(prefix='rava variants ') as folder:
            self.root=Path(folder)
            for case in variant_cases():self.source_test(case)
            self.diagnostics();self.bounds();self.runtime_bounds()
            rng=random.Random(self.seed)
            for i in range(self.generated):self.source_test(generated_variant(rng,i).case)
            if self.malformed:self.malformed_tests([c.source for c in variant_cases() if c.output is not None])
        result=self.write_report();result['generated_variant_cases']=self.generated;result['generated_arithmetic_cases']=0
        self.report.write_text(json.dumps(result,indent=2,ensure_ascii=False)+'\n');return result

def main(arguments:Optional[Sequence[str]]=None):
    p=argparse.ArgumentParser(description=__doc__)
    for name in ['compiler','runtime','report']:p.add_argument('--'+name,type=Path,required=True)
    p.add_argument('--generated',type=int,default=64);p.add_argument('--malformed',type=int,default=256);p.add_argument('--seed',type=int,default=SEED);p.add_argument('--timeout',type=float,default=30)
    a=p.parse_args(arguments)
    if a.generated<0 or a.malformed<0 or a.timeout<=0:p.error('case counts must be non-negative and timeout positive')
    q=VariantQualification(a.compiler,a.runtime,a.report,profile=PROFILE,generated=a.generated,malformed=a.malformed,seed=a.seed,timeout=a.timeout)
    try:result=q.run()
    except (OSError,ValueError) as error:print(str(error),file=sys.stderr);return 2
    print(result['counts']);return 0 if result['success'] else 1
if __name__=='__main__':sys.exit(main())
