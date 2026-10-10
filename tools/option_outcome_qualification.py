#!/usr/bin/env python3
"""Source conformance for optional values, outcomes, inference and propagation."""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import sys
import tempfile
from typing import Optional, Sequence
from native_qualification import PROFILE_RANK,Qualification,source_case,SEED
from control_qualification import function,match
from record_graph_qualification import record,repeat
from variant_payload_qualification import variant

PROFILE='m02-option-outcome'
PROFILE_RANK.setdefault(PROFILE,10)
ISSUE=variant('Issue',[('Missing',None),('Unavailable','String')])
OUT='Outcome of Int because Issue'


def option_match(value,yes='yield item',no='yield 42'):
    return match(value,[('is present with item',yes),('is absent',no)])


def outcome_match(value,yes='yield item',no='yield 42'):
    return match(value,[('is perfect with item',yes),('is imperfect with reason',no)])


def builtin_cases():
    cases=[]
    def good(name,source,output='42\n'):
        cases.append(source_case(name,source,profile=PROFILE,output=output,rules=('R012','R015','R021','R025','R026','R027')))
    def bad(name,source,code):
        cases.append(source_case(name,source,profile=PROFILE,diagnostic=code,rules=('R015','R021','R023','R027')))

    good('option_preflight',function('let result as Option of Int be present with 42\nreturn '+option_match('result')))
    for suffix,ty,value,expected,fallback in [('int','Int','42','42\n','0'),('number','Number','0.1+0.2','3/10\n','0.0'),('string','String','"ação🙂"','ação🙂\n','""'),('bool','Bool','true','true\n','false'),('unit','Unit','()','','()')]:
        good('option_present_'+suffix,function(f'let result as Option of {ty} be present with {value}\nreturn '+option_match('result','yield item','yield '+fallback),ty),expected)
        good('outcome_perfect_'+suffix,ISSUE+function(f'let result as Outcome of {ty} because Issue be perfect with {value}\nreturn '+outcome_match('result','yield item','yield '+fallback),ty),expected)
    good('option_absent_fallback',function('let result as Option of Int be absent\nreturn '+option_match('result')))
    good('option_return_type_context',function('return present with 42','Option of Int','make')+function('return '+option_match('call make()')))
    good('option_absent_return_context',function('return absent','Option of Int','make')+function('return '+option_match('call make()')))
    good('option_argument_context',function('return '+option_match('input'),'Int','unwrap','input of Option of Int')+function('return call unwrap(input: absent)'))
    good('option_later_local_constraint',function('return '+option_match('input'),'Int','unwrap','input of Option of Int')+function('let value be absent\nreturn call unwrap(input: value)'))
    good('option_later_alias_constraint',function('return '+option_match('input'),'Int','unwrap','input of Option of Int')+function('let first_value be absent\nlet alias_value be first_value\nreturn call unwrap(input: alias_value)'))
    good('option_present_infers_payload',function('let value be present with 42\nreturn '+option_match('value')))
    good('option_nested_absence',function('let result as Option of (Option of Int) be present with absent\nreturn '+option_match('result','yield '+option_match('item'),'yield 0')))
    good('option_nested_present',function('let result as Option of (Option of Int) be present with present with 42\nreturn '+option_match('result','yield '+option_match('item'),'yield 0')))
    good('option_nested_case_equality',function('let first_value as Option of (Option of Int) be absent\nlet second_value as Option of (Option of Int) be present with absent\nreturn first_value != second_value','Bool'),'true\n')
    good('option_conditional_inference',function('let value be when true then absent otherwise (present with 1)\nreturn '+option_match('value')))
    good('option_match_inference',function('let value be '+match('false',[('is true','yield present with 1'),('is false','yield absent')])+'return '+option_match('value')))
    box=record('Box',[('value','Int')])
    good('option_record_payload',box+function('let result as Option of Box be present with Box { value: 42 }\nreturn '+option_match('result','yield item.value','yield 0')))
    good('option_record_field',record('Envelope',[('item','Option of Int')])+function('let wrapped be Envelope { item: absent }\nreturn '+option_match('wrapped.item')))
    good('option_structural_equality',function('let result as Option of Int be present with 42\nreturn result is (present with 42)','Bool'),'true\n')
    good('option_guard_fallback',function('let value as Option of Int be present with 42\nreturn '+match('value',[('is present with item where item < 0','yield 0'),('is present with item','yield item'),('is absent','yield -1')])))
    good('outcome_imperfect_is_data',ISSUE+function('let result as '+OUT+' be imperfect with Missing\nlet recovered be '+outcome_match('result','yield item','yield 41')+'return recovered+1'))
    good('outcome_constructor_return_context',ISSUE+function('return perfect with 42',OUT,'make')+function('return '+outcome_match('call make()')))
    good('outcome_imperfect_return_context',ISSUE+function('return imperfect with Missing',OUT,'make')+function('return '+outcome_match('call make()')))
    good('outcome_string_reason',function('let result as Outcome of Int because String be imperfect with "missing"\nreturn '+outcome_match('result','yield item','yield when reason is "missing" then 42 otherwise 0')))
    good('outcome_typed_reason_payload',ISSUE+function('let result as '+OUT+' be imperfect with Unavailable with "offline"\nreturn '+outcome_match('result','yield item','yield '+match('reason',[('is Missing','yield 0'),('is Unavailable with details','yield when details is "offline" then 42 otherwise 1')]))))
    good('outcome_later_reason_constraint',ISSUE+function('return '+outcome_match('result'),'Int','recover','result of '+OUT)+function('let result be perfect with 42\nreturn call recover(result: result)'))
    good('outcome_later_value_constraint',ISSUE+function('return '+outcome_match('result'),'Int','recover','result of '+OUT)+function('let result be imperfect with Missing\nreturn call recover(result: result)'))
    good('outcome_recovery_continues',ISSUE+function('let result as '+OUT+' be imperfect with Missing\nlet value be '+outcome_match('result','yield item','yield 40')+'return value+2'))
    good('outcome_record_payload_return',ISSUE+box+function('return perfect with Box { value: 42 }','Outcome of Box because Issue','make')+function('return '+outcome_match('call make()','yield item.value','yield 0')))
    good('outcome_nested_option',ISSUE+function('let result as Outcome of (Option of Int) because Issue be perfect with present with 42\nreturn '+outcome_match('result','yield '+option_match('item'),'yield 0')))
    good('option_nested_outcome',ISSUE+function('let result as Option of (Outcome of Int because Issue) be present with imperfect with Missing\nreturn '+option_match('result','yield '+outcome_match('item'),'yield 0')))
    good('outcome_full_equality',ISSUE+function('let result as '+OUT+' be perfect with 42\nreturn result is (perfect with 42)','Bool'),'true\n')
    good('outcome_reason_equality',ISSUE+function('let left_value as '+OUT+' be imperfect with Missing\nlet right_value as '+OUT+' be imperfect with Missing\nreturn left_value is right_value','Bool'),'true\n')
    good('outcome_forwarded_record',ISSUE+record('Envelope',[('result',OUT)])+function('let result as '+OUT+' be imperfect with Missing\nreturn Envelope { result: result }','Envelope','make')+function('return '+outcome_match('call make().result')))
    good('outcome_branch_explicit_return',ISSUE+function('let result as '+OUT+' be imperfect with Missing\nlet recovered be '+outcome_match('result','yield item','return 42')+'return recovered'))
    good('outcome_second_operation_handled_locally',ISSUE+function('let first_result as '+OUT+' be imperfect with Missing\nreturn '+outcome_match('first_result','yield item','let replacement as '+OUT+' be perfect with 42\nyield '+outcome_match('replacement','yield item','yield 0'))))

    preserving=function('let value be input?\nreturn perfect with value+1',OUT,'advance','input of '+OUT)
    good('propagate_success',ISSUE+preserving+function('return '+outcome_match('call advance(input: perfect with 41)')))
    good('propagate_imperfect',ISSUE+preserving+function('return '+outcome_match('call advance(input: imperfect with Missing)','yield 0','yield 42')))
    forever=function('return call forever()','Int','forever')
    stops=function('let value be input?\nlet later be call forever()\nreturn perfect with value+later',OUT,'advance','input of '+OUT)
    good('propagate_skips_subsequent_call',ISSUE+forever+stops+function('return '+outcome_match('call advance(input: imperfect with Missing)','yield 0','yield 42')))
    to_text=function('let value be input?\nreturn perfect with "done"','Outcome of String because Issue','label','input of '+OUT)
    good('propagate_different_success_type',ISSUE+to_text+function('return '+outcome_match('call label(input: imperfect with Missing)','yield 0','yield 42')))
    pipeline=function('let value be take input\n  then it?\n  then it+1\n  yield it\nreturn perfect with value',OUT,'advance','input of '+OUT)
    good('propagate_in_pipeline',ISSUE+pipeline+function('return '+outcome_match('call advance(input: perfect with 41)')))
    good('propagate_from_pipeline_exits_function',ISSUE+pipeline+function('return '+outcome_match('call advance(input: imperfect with Missing)','yield 0','yield 42')))
    repetition=function('let value be repeat with state be input\n  let number be state?\n  finish with number\nreturn perfect with value',OUT,'unwrap','input of '+OUT)
    good('propagate_in_repeat',ISSUE+repetition+function('return '+outcome_match('call unwrap(input: perfect with 42)')))
    good('propagate_repeat_releases_scopes',ISSUE+repetition+function('return '+outcome_match('call unwrap(input: imperfect with Missing)','yield 0','yield 42')))
    good('outcome_repeat_preserves_reason',ISSUE+function('let result be repeat with state be (imperfect with Missing)\n  finish with state\nreturn '+outcome_match('result','yield item','yield 42')))

    bad('option_type_mismatch',function('let value as Option of Int be present with "42"\nreturn 42'),'E_TYPE')
    bad('option_nested_type_mismatch',function('let value as Option of (Option of Int) be present with present with "42"\nreturn 42'),'E_TYPE')
    bad('option_undetermined',function('let value be absent\nreturn 42'),'E_UNDETERMINED_TYPE')
    bad('option_used_as_payload',function('let value as Option of Int be present with 42\nreturn value'),'E_TYPE')
    bad('option_used_as_bool',function('let value as Option of Int be absent\nreturn when value then 42 otherwise 0'),'E_TYPE')
    bad('option_match_missing_case',function('let value as Option of Int be present with 42\nreturn '+match('value',[('is present with item','yield item')])),'E_EXHAUSTIVE')
    bad('option_guard_leaves_case',function('let value as Option of Int be present with 42\nreturn '+match('value',[('is present with item where true','yield item'),('is absent','yield 0')])),'E_EXHAUSTIVE')
    bad('option_perform',function('perform present with 42\nreturn 42'),'E_TYPE')
    bad('outcome_perform',ISSUE+function('perform perfect with 42\nreturn 42'),'E_TYPE')
    bad('outcome_unused_binding',ISSUE+function('let result as '+OUT+' be perfect with 42\nreturn 42'),'E_UNCONSUMED_RESULT')
    bad('outcome_unused_imperfect',ISSUE+function('let result as '+OUT+' be imperfect with Missing\nreturn 42'),'E_UNCONSUMED_RESULT')
    bad('outcome_reason_type_mismatch',ISSUE+function('return imperfect with "missing"',OUT),'E_TYPE')
    bad('outcome_value_type_mismatch',ISSUE+function('return perfect with "42"',OUT),'E_TYPE')
    bad('outcome_is_not_bool',ISSUE+function('let result as '+OUT+' be perfect with 42\nreturn when result then 42 otherwise 0'),'E_TYPE')
    bad('outcome_is_not_payload',ISSUE+function('let result as '+OUT+' be perfect with 42\nreturn result'),'E_TYPE')
    bad('outcome_pattern_on_option',function('let result as Option of Int be present with 42\nreturn '+outcome_match('result')),'E_TYPE')
    bad('option_pattern_on_outcome',ISSUE+function('let result as '+OUT+' be perfect with 42\nreturn '+option_match('result')),'E_TYPE')
    bad('outcome_undetermined_reason',function('let result be perfect with 42\nreturn '+outcome_match('result')),'E_UNDETERMINED_TYPE')
    bad('outcome_reason_identity_mismatch',ISSUE+variant('Other',[('Missing',None)])+function('let result as Outcome of Int because Other be imperfect with Other.Missing\nlet number be result?\nreturn perfect with number',OUT),'E_TYPE')
    bad('propagation_in_plain_function',ISSUE+function('let result as '+OUT+' be perfect with 42\nreturn result?'),'E_TYPE')
    bad('propagation_of_option',ISSUE+function('let result as Option of Int be present with 42\nlet number be result?\nreturn perfect with number',OUT),'E_TYPE')
    bad('propagation_of_domain_variant',ISSUE+function('let result be Missing\nlet number be result?\nreturn perfect with number',OUT),'E_TYPE')
    bad('propagation_of_bool',ISSUE+function('let value be true?\nreturn perfect with 42',OUT),'E_TYPE')
    bad('repeated_propagation',ISSUE+function('let result as '+OUT+' be perfect with 42\nlet number be result??\nreturn perfect with number',OUT),'E_PARSE')
    bad('option_payload_scope',function('let value as Option of Int be present with 42\nlet answer be '+option_match('value')+'return item'),'E_SCOPE')
    good('outcome_false_is_a_successful_value',ISSUE+function('let result as Outcome of Bool because Issue be perfect with false\nreturn '+outcome_match('result','yield item','yield true'),'Bool'),'false\n')
    handled=function('let result as '+OUT+' be perfect with 42\n'+match('flag',[('is true','return '+outcome_match('result')),('is false','return '+outcome_match('result'))]),'Int','choose','flag of Bool')
    good('outcome_consumed_on_both_return_paths',ISSUE+handled+function('return call choose(flag: false)'))
    unused=function('let result as '+OUT+' be perfect with 42\n'+match('flag',[('is true','return '+outcome_match('result')),('is false','return 0')]),'Int','choose','flag of Bool')
    bad('outcome_unused_on_one_return_path',ISSUE+unused+function('return call choose(flag: true)'),'E_UNCONSUMED_RESULT')
    bad('outcome_forwarded_alias_unused',ISSUE+function('let original as '+OUT+' be perfect with 42\nlet alias_value be original\nreturn 42'),'E_UNCONSUMED_RESULT')
    simulated=variant('Simulated',[('Perfect','Int'),('Imperfect','Issue')])
    bad('propagation_requires_the_builtin_outcome',ISSUE+simulated+function('let result be Simulated.Perfect with 42\nlet value be result?\nreturn perfect with value',OUT),'E_TYPE')
    consumers=function('return '+option_match('value'),'Int','number','value of Option of Int')+function('return '+option_match('value','yield item','yield "empty"'),'String','text','value of Option of String')
    bad('option_local_inference_is_monomorphic',consumers+function('let value be absent\nlet number be call number(value: value)\nlet text be call text(value: value)\nreturn number'),'E_TYPE')
    return cases


class OutcomeQualification(Qualification):
    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():raise ValueError('a compiler/runtime pair is required')
        with tempfile.TemporaryDirectory(prefix='rava builtin outcomes ') as folder:
            self.root=Path(folder);cases=builtin_cases()
            self.source_test(cases[0])
            if self.results[-1]['status']!='passed':return self.write_report()
            for case in cases[1:]:self.source_test(case)
            if self.malformed:self.malformed_tests([c.source for c in cases if c.output is not None])
        return self.write_report()


def main(args:Optional[Sequence[str]]=None)->int:
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--compiler',type=Path,required=True);p.add_argument('--runtime',type=Path,required=True);p.add_argument('--report',type=Path,required=True)
    p.add_argument('--malformed',type=int,default=128);p.add_argument('--timeout',type=float,default=90)
    values=p.parse_args(args)
    if values.malformed<0 or values.timeout<=0:p.error('case count must be non-negative and timeout positive')
    q=OutcomeQualification(values.compiler,values.runtime,values.report,profile=PROFILE,timeout=values.timeout,seed=SEED,generated=0,malformed=values.malformed)
    try:r=q.run()
    except (ValueError,OSError) as e:print(str(e),file=sys.stderr);return 2
    print(r['counts']);return 0 if r['success'] else 1

if __name__=='__main__':sys.exit(main())
