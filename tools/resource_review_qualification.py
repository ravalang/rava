"""Run independent M05 exact-value and source-boundary cases on fixed artifacts."""
from __future__ import annotations
import argparse
import json
import tempfile
from pathlib import Path
from typing import Sequence
from native_qualification import Qualification, ProcessResult, run_command
from resource_review_cases import Case, fixed_cases, temporal_cases, rounding_cases, calendar_cases, calendar_nanosecond_cases


def checked_diagnostic(process: ProcessResult, expected: str) -> str:
    problem=Qualification.process_problem(process,1)
    if problem:return problem
    try:
        report=json.loads(process.stderr)
        diagnostics=report['diagnostics']
        if report.get('success') is not False:
            return 'source rejection requires success=false'
        if not any(d.get('code')==expected for d in diagnostics):
            return 'expected diagnostic '+expected
    except (ValueError,KeyError,TypeError):
        return 'invalid diagnostic JSON'
    return ''


class ResourceQualification(Qualification):
    def __init__(self,*args,native: bool=False,reference: bool=True,**kwargs):
        super().__init__(*args,**kwargs)
        self.native=native
        self.reference=reference

    def case(self,case: Case):
        source=case.source.encode()
        path,executable=self.new_source(source)
        runnable=None
        checked=self.invoke(['check',path,'--json'])
        processes=[checked]
        if case.diagnostic:
            problem=checked_diagnostic(checked,case.diagnostic)
        else:
            problem=self.process_problem(checked)
            if not problem:
                try:
                    result=json.loads(checked.stdout)
                    if result.get('success') is not True:
                        problem='check result did not report success'
                except (ValueError,TypeError):problem='invalid check JSON'
            if not problem and self.reference:
                result=self.invoke(['reference',path,'--json']);processes.append(result)
                problem=self.process_problem(result)
                if not problem:
                    try:
                        payload=json.loads(result.stdout)
                        if payload.get('success') is not True or payload.get('output')!=case.output:
                            problem=f'reference output {payload.get("output")!r}; expected {case.output!r}'
                    except (ValueError,TypeError):problem='invalid reference JSON'
            if not problem and self.native:
                built=self.invoke(['build',path,'-o',executable]);processes.append(built)
                problem=self.process_problem(built)
                if not problem:
                    header=executable.read_bytes()[:4]
                    if header not in [b'\x7fELF',b'\xcf\xfa\xed\xfe',b'\xfe\xed\xfa\xcf']:
                        problem='native binary header is invalid'
                if not problem:
                    elsewhere=executable.parent/'relocated';elsewhere.mkdir();runnable=elsewhere/'app';executable.rename(runnable)
                    environment={k:v for k,v in self.environment.items() if not k.startswith('RAVA_')}
                    environment['PATH']='/usr/bin:/bin'
                    result=run_command([runnable],cwd=elsewhere,environment=environment,timeout=self.timeout);processes.append(result)
                    problem=self.process_problem(result)
                    if not problem and (result.stdout!=case.output or result.stderr):
                        problem=f'native output {result.stdout!r}; expected {case.output!r}; stderr {result.stderr[:160]!r}'
        if path.read_bytes()!=source:problem='source file changed during checking or execution'
        if not problem:self.release_executable(runnable)
        self.record(case.name,not problem,category='resource_source',problem=problem,processes=processes,source=source,rules=case.rules)


def main(arguments: Sequence[str]=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--compiler',type=Path,required=True)
    parser.add_argument('--runtime',type=Path,required=True)
    parser.add_argument('--report',type=Path,required=True)
    parser.add_argument('--native',action='store_true')
    parser.add_argument('--no-reference',action='store_true')
    parser.add_argument('--rounding',type=int,default=128)
    parser.add_argument('--temporal',type=int,default=64)
    parser.add_argument('--timeout',type=float,default=60)
    parser.add_argument('--seed',type=int,default=20260920)
    parser.add_argument('--case',action='append')
    args=parser.parse_args(arguments)
    if args.rounding<0 or args.temporal<0:parser.error('case counts must be nonnegative')
    if not args.compiler.is_file() or not args.runtime.is_file():parser.error('compiler and runtime files must exist')
    q=ResourceQualification(args.compiler,args.runtime,args.report,profile='m05-resource-review',timeout=args.timeout,
        seed=args.seed,generated=args.rounding+args.temporal,malformed=0,native=args.native,reference=not args.no_reference)
    cases=list(fixed_cases())+list(rounding_cases(args.seed,args.rounding))+list(temporal_cases(args.seed,args.temporal))+list(calendar_cases())+list(calendar_nanosecond_cases())
    if args.case:
        names=set(args.case);selected=[c for c in cases if c.name in names]
        if names-{c.name for c in selected}:parser.error('unknown selected case')
        cases=selected
    with tempfile.TemporaryDirectory(prefix='rava-resource-review-') as directory:
        q.root=Path(directory).resolve()
        for case in cases:q.case(case)
    report=q.write_report();print(report['counts'])
    return 0 if report['success'] else 1

if __name__=='__main__':raise SystemExit(main())
