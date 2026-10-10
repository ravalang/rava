#!/usr/bin/env python3
"""Native repetition, nested control targets, and iteration storage checks."""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import random
import sys
import tempfile
from typing import List, Optional, Sequence
from native_qualification import Qualification, SEED, SourceCase, source_case, program, run_command


def count_program(count: int, increment: int=1, target: int=42) -> str:
    return f"def main() ret Int =\n  return repeat with remaining be {count}\n    when remaining <= 0\n      is true then\n        finish with {target}\n      is false then\n        next with remaining - {increment}\n"


def repeat_cases() -> List[SourceCase]:
    cases: List[SourceCase]=[]
    def add(name,source,output=None,diagnostic=None):
        cases.append(source_case(name,source,profile="m02-repeat",output=output,diagnostic=diagnostic,rules=("R018","R020","R021","R048")))
    add("repeat_immediate",count_program(0),"42\n")
    add("repeat_count",count_program(100000),"42\n")
    add("repeat_state_result_differ",'def main() ret String =\n  return repeat with remaining be 3\n    when remaining\n      is 0 then\n        finish with "done"\n      otherwise\n        next with remaining - 1\n',"done\n")
    add("repeat_exact_number","def main() ret Number =\n  return repeat with total be 0.0\n    when total >= 1000.0\n      is true then\n        finish with total\n      is false then\n        next with total + 0.1\n","1000\n")
    add("repeat_string_state",'def main() ret String =\n  return repeat with text be ""\n    when text\n      is "xxx" then\n        finish with text\n      otherwise\n        next with call concatenate(left: text, right: "x")\n',"xxx\n")
    add("repeat_unicode_state",'def main() ret String =\n  return repeat with text be ""\n    when text\n      is "🙂🙂" then\n        finish with text\n      otherwise\n        next with call concatenate(right: "🙂", left: text)\n',"🙂🙂\n")
    add("repeat_bool_state","def main() ret Int =\n  return repeat with flag be false\n    when flag\n      is true then\n        finish with 42\n      is false then\n        next with true\n","42\n")
    add("repeat_unit_state","def main() ret Int =\n  return repeat with state be ()\n    finish with 42\n","42\n")
    add("repeat_bound_result","def main() ret Int =\n  let result be repeat with state be 40\n    finish with state\n  return result + 2\n","42\n")
    add("repeat_outer_binding","def main() ret Int =\n  let offset be 42\n  return repeat with remaining be 10\n    when remaining\n      is 0 then\n        finish with offset\n      otherwise\n        next with remaining - 1\n","42\n")
    add("repeat_state_shadows_outer","def main() ret Int =\n  let state be 20\n  let result be repeat with state be 22\n    finish with state\n  return result + state\n","42\n")
    add("repeat_subject_preserved","def calculate(value of Int) ret Int =\n  let result be repeat with state be 20\n    finish with state + it\n  return result\n"+program("call calculate(value: 22)"),"42\n")
    add("repeat_subject_restored","def calculate(value of Int) ret Int =\n  let result be repeat with state be 20\n    finish with state\n  return result + it\n"+program("call calculate(value: 22)"),"42\n")
    add("repeat_nested","def main() ret Int =\n  let answer be repeat with outer be 3\n    when outer\n      is 0 then\n        finish with 42\n      otherwise\n        let changed be repeat with inner be outer\n          when inner\n            is 0 then\n              finish with outer - 1\n            otherwise\n              next with inner - 1\n        next with changed\n  return answer\n","42\n")
    add("repeat_nested_same_name","def main() ret Int =\n  return repeat with state be 20\n    let inner be repeat with state be 22\n      finish with state\n    finish with state + inner\n","42\n")
    add("repeat_match_local_yield","def main() ret Int =\n  return repeat with state be 40\n    let increment be when true\n      is true then\n        yield 2\n      is false then\n        yield 0\n    finish with state + increment\n","42\n")
    add("repeat_pipeline_stage","def main() ret Int =\n  return take 40\n    then repeat with state be it\n      finish with state + 1\n    then it + 1\n    yield it\n","42\n")
    add("repeat_pipeline_yield","def main() ret Int =\n  return take 40\n    yield repeat with state be it\n      finish with state + 2\n","42\n")
    add("repeat_pipeline_inside","def main() ret Int =\n  return repeat with state be 40\n    let changed be take state\n      then it + 2\n      yield it\n    finish with changed\n","42\n")
    add("repeat_next_through_pipeline","def main() ret Int =\n  return repeat with state be 2\n    let result be take state\n      then when it\n        is 0 then\n          finish with 42\n        otherwise\n          next with state - 1\n      yield it\n","42\n")
    add("repeat_return_through_nested","def main() ret Int =\n  return repeat with outer be 1\n    let inner be repeat with nested be 1\n      return 42\n","42\n")
    add("repeat_return_pipeline","def main() ret Int =\n  return take 10\n    then repeat with state be it\n      return 42\n    then it + 1\n    yield it\n","42\n")
    add("repeat_finish_ancestor_string",'def main() ret String =\n  let name be "outer🙂"\n  return repeat with remaining be 100000\n    when remaining\n      is 0 then\n        finish with name\n      otherwise\n        let temporary be call concatenate(left: name, right: "!")\n        next with remaining - 1\n',"outer🙂\n")
    add("repeat_temporary_string_result",'def main() ret String =\n  let result be repeat with state be "hello"\n    finish with call concatenate(left: state, right: "🙂")\n  return call concatenate(left: result, right: "!")\n',"hello🙂!\n")
    add("repeat_function_call","def decrement(value of Int) ret Int =\n  return value - 1\ndef main() ret Int =\n  return repeat with state be 1000\n    when state\n      is 0 then\n        finish with 42\n      otherwise\n        next with call decrement(value: state)\n","42\n")
    tail="def count(value of Int) ret Int =\n  return repeat with state be value\n    when state\n      is 0 then\n        finish with 42\n      otherwise\n        finish with call count(value: state - 1)\n"+program("call count(value: 100000)")
    add("repeat_tail_finish",tail,"42\n")
    add("repeat_tail_return",tail.replace("finish with call count", "return call count"),"42\n")
    add("repeat_nested_tail", "def count(value of Int) ret Int =\n  return repeat with outer be value\n    let selected be repeat with inner be outer\n      when inner\n        is 0 then\n          return 42\n        otherwise\n          return call count(value: inner - 1)\n"+program("call count(value: 100000)"),"42\n")
    add("repeat_finish_bool","def main() ret Bool =\n  return repeat with state be 1\n    finish with state == 1\n","true\n")
    add("repeat_unit_perform","def main() ret Int =\n  perform repeat with state be ()\n    finish with ()\n  return 42\n","42\n")
    add("repeat_finish_then_next_outer","def main() ret Int =\n  return repeat with outer be 3\n    let inner be repeat with state be true\n      finish with ()\n    when outer\n      is 0 then\n        finish with 42\n      otherwise\n        next with outer - 1\n","42\n")
    add("repeat_crlf",count_program(5).replace("\n","\r\n"),"42\n")
    add("repeat_no_final_newline",count_program(5).rstrip("\n"),"42\n")
    negative=[
        ("repeat_next_type","def main() ret Int =\n  return repeat with state be 0\n    next with true\n","E_TYPE"),
        ("repeat_numeric_state_distinct","def main() ret Int =\n  return repeat with state be 0\n    next with 0.0\n","E_TYPE"),
        ("repeat_finish_type",'def main() ret Int =\n  return repeat with state be 0\n    finish with "wrong"\n',"E_TYPE"),
        ("repeat_finish_branches",'def main() ret Int =\n  let result be repeat with state be true\n    when state\n      is true then\n        finish with 42\n      is false then\n        finish with "wrong"\n  return result\n',"E_TYPE"),
        ("repeat_body_fallthrough","def main() ret Int =\n  return repeat with state be 0\n    let local be state + 1\n","E_MISSING_RETURN"),
        ("repeat_statement_match_fallthrough","def main() ret Int =\n  return repeat with state be true\n    when state\n      is true then\n        finish with 42\n      is false then\n        perform ()\n","E_MISSING_RETURN"),
        ("repeat_yield_boundary","def main() ret Int =\n  return repeat with state be 0\n    yield 42\n","E_EXIT_TARGET"),
        ("repeat_nested_yield_boundary","def main() ret Int =\n  return when true\n    is anything then\n      yield repeat with state be 0\n        yield 42\n","E_EXIT_TARGET"),
        ("repeat_skip_target","def main() ret Int =\n  return repeat with state be 0\n    skip\n","E_EXIT_TARGET"),
        ("repeat_stop_target","def main() ret Int =\n  return repeat with state be 0\n    stop\n","E_EXIT_TARGET"),
        ("repeat_next_outside","def main() ret Int =\n  next with 42\n","E_EXIT_TARGET"),
        ("repeat_finish_outside","def main() ret Int =\n  finish with 42\n","E_EXIT_TARGET"),
        ("repeat_duplicate_state","def main() ret Int =\n  return repeat with state be 0\n    let state be 42\n    finish with state\n","E_SCOPE"),
        ("repeat_state_scope_escape","def main() ret Int =\n  let result be repeat with state be 42\n    finish with state\n  return state\n","E_SCOPE"),
        ("repeat_no_implicit_subject","def main() ret Int =\n  return repeat with state be 42\n    finish with it\n","E_SUBJECT"),
        ("repeat_unreachable_after_next","def main() ret Int =\n  return repeat with state be 42\n    next with state\n    finish with state\n","E_UNREACHABLE"),
        ("repeat_unreachable_after_finish","def main() ret Int =\n  return repeat with state be 42\n    finish with state\n    next with state\n","E_UNREACHABLE"),
        ("repeat_nonlocal_all_paths","def main() ret Int =\n  let unused be repeat with state be 42\n    return state\n  return unused\n","E_UNREACHABLE"),
        ("repeat_missing_with","def main() ret Int =\n  return repeat state be 42\n    finish with state\n","E_PARSE"),
        ("repeat_missing_be","def main() ret Int =\n  return repeat with state 42\n    finish with state\n","E_PARSE"),
        ("repeat_next_missing_with","def main() ret Int =\n  return repeat with state be 42\n    next state\n","E_PARSE"),
    ]
    for name,source,diagnostic in negative:add(name,source,diagnostic=diagnostic)
    return cases


def generated_repeat(rng: random.Random,index: int) -> SourceCase:
    start=rng.randrange(-100,101)
    step=rng.randrange(1,9)
    bound=start+rng.randrange(0,50)
    result=start
    while result < bound: result+=step
    source=f"def main() ret Int =\n  let result be repeat with state be {start}\n    when state >= {bound}\n      is true then\n        finish with state\n      is false then\n        next with state + {step}\n  return result\n"
    if index % 2:
        source=f"def main() ret Int =\n  let result be repeat with state be {start}\n    when state >= {bound}\n      is true then\n        finish with state\n      is false then\n        let advanced be repeat with inner be {step}\n          when inner <= 0\n            is true then\n              finish with state + {step}\n            is false then\n              next with inner - 1\n        next with advanced\n  return result\n"
    return source_case(f"generated_repeat_{index:04}",source,profile="m02-repeat",output=f"{result}\n",rules=("R048",))


class RepeatQualification(Qualification):
    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file(): raise ValueError("built artifacts required")
        with tempfile.TemporaryDirectory(prefix="rava repeat ") as name:
            self.root=Path(name)
            cases=repeat_cases()
            for case in cases:self.source_test(case)
            rng=random.Random(self.seed)
            for index in range(self.generated):self.source_test(generated_repeat(rng,index))
            self.malformed_tests([case.source for case in cases if case.output is not None])
            budget_cases=[
                ("repeat_bounded_storage",count_program(100000),{"RAVA_MAX_VALUES":"16","RAVA_MAX_FRAMES":"3","RAVA_MAX_HEAP_BYTES":"4096"},0,"42\n"),
                ("repeat_bounded_nested_tail",next(c.source.decode() for c in cases if c.name=="repeat_nested_tail"),{"RAVA_MAX_VALUES":"24","RAVA_MAX_FRAMES":"4"},0,"42\n"),
                ("repeat_nonallocating_step_limit","def main() ret Unit =\n  return repeat with state be ()\n    next with ()\n",{"RAVA_MAX_STEPS":"1000"},70,"execution step"),
                ("repeat_boolean_step_limit","def main() ret Bool =\n  return repeat with state be true\n    next with not state\n",{"RAVA_MAX_STEPS":"1000"},70,"execution step"),
            ]
            for name,source,limits,status,expected in budget_cases:
                file,exe=self.new_source(source.encode());built=self.invoke(["build",file,"-o",exe]);processes=[built];problem=self.process_problem(built)
                if not problem:
                    env={k:v for k,v in self.environment.items() if not k.startswith("RAVA_")};env.update(limits)
                    result=run_command([exe],environment=env,timeout=self.timeout);processes.append(result)
                    problem=self.process_problem(result,status)
                    if not problem and (result.stdout!=expected if status==0 else expected not in result.stderr):problem="runtime result or limit differs"
                self.record(name,not problem,category="runtime",processes=processes,problem=problem,source=source.encode())
        report=self.write_report();report['generated_arithmetic_cases']=0;report['generated_repeat_cases']=self.generated
        self.report.write_text(json.dumps(report,indent=2,ensure_ascii=False)+'\n');return report


def main(arguments: Optional[Sequence[str]]=None)->int:
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ['compiler','runtime','report']:parser.add_argument('--'+name,type=Path,required=True)
    parser.add_argument('--generated',type=int,default=128);parser.add_argument('--malformed',type=int,default=512)
    parser.add_argument('--seed',type=int,default=SEED);parser.add_argument('--timeout',type=float,default=20)
    args=parser.parse_args(arguments)
    if args.generated<0 or args.malformed<0 or args.timeout<=0:parser.error('invalid campaign limits')
    q=RepeatQualification(args.compiler,args.runtime,args.report,profile='m02-repeat',timeout=args.timeout,seed=args.seed,generated=args.generated,malformed=args.malformed)
    try:r=q.run()
    except (ValueError,OSError) as error:print(str(error),file=sys.stderr);return 2
    print(r['counts']);return 0 if r['success'] else 1

if __name__=='__main__':sys.exit(main())
