#!/usr/bin/env python3
"""Qualification for typed repeat state and lexical loop transfers."""
from __future__ import annotations
import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import random
import sys
import tempfile
from typing import List, Optional, Sequence
from native_qualification import PROFILE_RANK, Qualification, SourceCase, source_case, SEED, run_command
from control_qualification import function, match

PROFILE = 'm02-repeat'
PROFILE_RANK.setdefault(PROFILE, 5)


def repeat(initial: str, body: str, name: str = 'state') -> str:
    import textwrap
    return f'repeat with {name} be {initial}\n' + textwrap.indent(body.rstrip()+'\n', '  ')


def repeat_cases() -> List[SourceCase]:
    cases = []
    def good(name, text, output='42\n'):
        cases.append(source_case(name,text,profile=PROFILE,output=output,rules=('R020','R021','R048','R070')))
    def bad(name,text,code):
        cases.append(source_case(name,text,profile=PROFILE,diagnostic=code,rules=('R020','R021','R048','R070')))
    good('repeat_immediate_finish',function('return '+repeat('42','finish with state')))
    good('repeat_result_differs_from_state',function('return '+repeat('true','finish with 42')))
    good('repeat_number_state',function('return '+repeat('0.1',match('state < 1.0',[('is true','next with state + 0.1'),('is false','finish with state')])), 'Number'),'1\n')
    good('repeat_string_state',function('return '+repeat('""',match('state == "xxx"',[('is true','finish with state'),('is false','next with call concatenate(left: state, right: "x")')])), 'String'),'xxx\n')
    good('repeat_bool_transition',function('return '+repeat('false',match('state',[('is true','finish with 42'),('is false','next with true')]))))
    good('repeat_unit_state',function('return '+repeat('()','finish with state'), 'Unit'),'')
    good('repeat_countdown',function('return '+repeat('100',match('state == 0',[('is true','finish with 42'),('is false','next with state - 1')]))))
    good('repeat_return_function',function('let result as String be '+repeat('0','return 42')))
    good('repeat_early_return_from_match',function('let result be '+repeat('1',match('state == 1',[('is true','return 42'),('is false','finish with 7')]))+'return result'))
    good('repeat_binding_value',function('let result be '+repeat('40','finish with state + 2')+'return result'))
    good('repeat_outer_name_shadow',function('let state be 40\nlet result be '+repeat('state+1','finish with state + 1')+'return result'))
    good('repeat_binding_restoration',function('let state be 40\nlet result be '+repeat('2','finish with state')+'return state + result'))
    transform=function('let result be '+repeat('40','finish with state + it')+'return result','Int','transform','value of Int')
    good('repeat_preserves_outer_subject',transform+function('return call transform(value: 2)'))
    good('repeat_match_local_yield',function('return '+repeat('40','let extra be '+match('true',[('is true','yield 2'),('is false','yield 0')])+'finish with state + extra')))
    inner=repeat('10',match('state < 20',[('is true','next with state + 1'),('is false','finish with state')]))
    good('repeat_nested_nearest_finish',function('return '+repeat('22','let inner be '+inner+'finish with state + inner')))
    inner=repeat('2',match('inner > 0',[('is true','next with inner - 1'),('is false','finish with 1')]),'inner')
    good('repeat_nested_next_targets',function('return '+repeat('0','let extra be '+inner+match('state < 42',[('is true','next with state + extra'),('is false','finish with state')]))))
    good('repeat_nested_return',function('return '+repeat('0','let inner be '+repeat('true','return 42','flag'))))
    pipe='take state\n  then it + 2\n  yield it'
    good('repeat_pipeline_local_value',function('return '+repeat('40','let result be '+pipe+'\nfinish with result')))
    inside=repeat('it','finish with state + 2')
    good('pipeline_stage_repeat',function('return take 40\n  then '+inside.replace('\n','\n  ').rstrip()+'\n  yield it'))
    outer=match('true',[('is true','yield '+repeat('40','finish with state+2')),('is false','yield 0')])
    good('match_yield_repeat',function('return '+outer))
    good('repeat_unit_perform',function('perform '+repeat('1','finish with ()')+'return 42'))
    good('repeat_multiple_finish_results',function('return '+repeat('true',match('state',[('is true','finish with 42'),('is false','finish with 0')]))))

    tail = function('return '+repeat('value',match('state == 0',[('is true','finish with 42'),('is false','finish with call countdown(value: state-1)')])),'Int','countdown','value of Int')
    good('repeat_finish_tail_call',tail+function('return call countdown(value: 100000)'))
    nested_tail = function('return '+repeat('value','return '+repeat('outer',match('inner == 0',[('is true','finish with 42'),('is false','finish with call countdown(value: inner-1)')]),'inner'),'outer'),'Int','countdown','value of Int')
    good('repeat_nested_tail_scope_unwind',nested_tail+function('return call countdown(value: 100000)'))
    passed = function('return '+repeat('remaining',match('state == 0',[('is true','finish with text'),('is false','finish with call retain(remaining: state-1, text: text)')])),'String','retain','remaining of Int, text of String')
    good('repeat_tail_keeps_outer_string_argument',passed+function('return call retain(remaining: 100000, text: "kept🙂")','String'),'kept🙂\n')
    good('repeat_nested_local_result_then_next',function('return '+repeat('0','let inner be '+repeat('state','finish with inner+1','inner')+match('inner >= 42',[('is true','finish with inner'),('is false','next with inner')]))))
    bad('repeat_next_type_mismatch',function('return '+repeat('1','next with false')),'E_TYPE')
    bad('repeat_finish_type_mismatch',function('return '+repeat('true',match('state',[('is true','finish with 42'),('is false','finish with false')]))),'E_TYPE')
    bad('repeat_return_type_mismatch',function('return '+repeat('1','return false')),'E_TYPE')
    bad('repeat_fallthrough',function('return '+repeat('1','let value be state + 1')),'E_MISSING_RETURN')
    bad('repeat_direct_yield_barrier',function('return '+repeat('1','yield state')),'E_EXIT_TARGET')
    bad('repeat_nested_pipeline_yield_barrier',function('return take 1\n  then '+repeat('it','yield state').replace('\n','\n  ').rstrip()+'\n  yield it'),'E_EXIT_TARGET')
    bad('repeat_after_next_unreachable',function('return '+repeat('1','next with state\nfinish with 42')),'E_UNREACHABLE')
    bad('repeat_after_finish_unreachable',function('return '+repeat('1','finish with 42\nreturn 0')),'E_UNREACHABLE')
    bad('repeat_scope_does_not_escape',function('let result be '+repeat('42','finish with state')+'return state'),'E_SCOPE')
    bad('repeat_initializer_cannot_see_own_state',function('return '+repeat('state','finish with 42')),'E_SCOPE')
    bad('repeat_no_new_subject',function('return '+repeat('42','finish with it')),'E_SUBJECT')
    bad('repeat_state_duplicate_binding',function('return '+repeat('1','let state be 2\nfinish with state')),'E_SCOPE')
    bad('repeat_skip_requires_for',function('return '+repeat('1','skip')),'E_EXIT_TARGET')
    bad('repeat_stop_requires_for',function('return '+repeat('1','stop')),'E_EXIT_TARGET')
    bad('repeat_perform_requires_unit',function('perform '+repeat('1','finish with 42')+'return 0'),'E_TYPE')
    bad('repeat_all_return_followed_by_statement',function('let result be '+repeat('1','return 42')+'return 0'),'E_UNREACHABLE')
    return cases


@dataclass(frozen=True)
class Countdown:
    case: SourceCase
    start: int
    step: int
    offset: int
    def expected(self):
        value=self.start
        while value>0: value-=self.step
        return value+self.offset


def generated_repeat(rng,index):
    start=rng.randrange(0,501);step=rng.randrange(1,20);offset=rng.randrange(-1000,1001)
    closed=start-((start+step-1)//step)*step+offset
    text=function('return '+repeat(str(start),match('state <= 0',[('is true',f'finish with state + ({offset})'),('is false',f'next with state - {step}')])))
    return Countdown(source_case(f'generated_repeat_{index:04}',text,profile=PROFILE,output=f'{closed}\n',rules=('R048',)),start,step,offset)


class RepeatQualification(Qualification):
    def bounded_loops(self):
        cases=[
            ('repeat_bounded_countdown',function('return '+repeat('100000',match('state == 0',[('is true','finish with 42'),('is false','next with state - 1')]))),{'RAVA_MAX_FRAMES':'2','RAVA_MAX_VALUES':'16','RAVA_MAX_HEAP_BYTES':'4096'},0,'42\n',''),
            ('repeat_steps_detect_divergence',function('return '+repeat('true','next with state')),{'RAVA_MAX_STEPS':'1000'},70,'','execution step'),
        ]
        for name,text,limits,status,expected,message in cases:
            source,executable=self.new_source(text.encode());built=self.invoke(['build',source,'-o',executable]);processes=[built]
            problem=self.process_problem(built)
            if not problem:
                env={k:v for k,v in self.environment.items() if not k.startswith('RAVA_')};env.update(limits)
                result=run_command([executable],cwd=source.parent,environment=env,timeout=self.timeout);processes.append(result)
                problem=self.process_problem(result,status)
                if not problem and (result.stdout!=expected or message not in result.stderr):problem='loop control result or limit differs'
            self.record(name,not problem,category='runtime_control',processes=processes,problem=problem,source=text.encode())

    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():raise ValueError('compiler and runtime are required')
        with tempfile.TemporaryDirectory(prefix='rava repeat ') as root:
            self.root=Path(root)
            for case in repeat_cases():self.source_test(case)
            rng=random.Random(self.seed)
            for index in range(self.generated):self.source_test(generated_repeat(rng,index).case)
            self.bounded_loops()
            if self.malformed:self.malformed_tests([case.source for case in repeat_cases() if case.output is not None])
        report=self.write_report();report['generated_repeat_cases']=self.generated;report['generated_arithmetic_cases']=0
        self.report.write_text(json.dumps(report,indent=2,ensure_ascii=False)+'\n',encoding='utf-8');return report


def main(arguments:Optional[Sequence[str]]=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--compiler',type=Path,required=True);parser.add_argument('--runtime',type=Path,required=True);parser.add_argument('--report',type=Path,required=True)
    parser.add_argument('--generated',type=int,default=64);parser.add_argument('--malformed',type=int,default=256);parser.add_argument('--seed',type=int,default=SEED);parser.add_argument('--timeout',type=float,default=20)
    args=parser.parse_args(arguments)
    if args.generated<0 or args.malformed<0 or args.timeout<=0:parser.error('positive timeout and non-negative counts required')
    q=RepeatQualification(args.compiler,args.runtime,args.report,profile=PROFILE,timeout=args.timeout,seed=args.seed,generated=args.generated,malformed=args.malformed)
    try:report=q.run()
    except (OSError,ValueError) as error:print(str(error),file=sys.stderr);return 2
    print(report['counts']);return 0 if report['success'] else 1


if __name__=='__main__':sys.exit(main())
