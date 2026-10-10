#!/usr/bin/env python3
"""M03 source, native and reference qualification with canonical-tree oracles."""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import random
import sys
import tempfile
from typing import Optional, Sequence
from native_qualification import Qualification, run_command, SEED
from narrative_cases import all_cases, PROFILE
from narrative_generated import generated_case
from narrative_boundaries import runtime_cases, data_runtime_cases
from narrative_oracle import output as oracle_output


class NarrativeQualification(Qualification):
    def __init__(self,*args,case_filter='',reference=False,static_only=False,boundaries=False,**kwargs):
        super().__init__(*args,**kwargs)
        self.case_filter=case_filter
        self.reference=reference
        self.static_only=static_only
        self.boundaries=boundaries

    def check_only(self,case):
        source,_=self.new_source(case.source)
        result=self.invoke(['check',source,'--json'])
        expected=0 if case.output is not None else 1
        problem=self.process_problem(result,expected)
        if not problem:
            try:
                report=json.loads(result.stdout or result.stderr)
                if report.get('success') != (expected==0):problem='diagnostic success field differs from process result'
                if case.diagnostic and not any(d.get('code')==case.diagnostic for d in report.get('diagnostics',[])):
                    problem='expected '+case.diagnostic
            except (ValueError,TypeError,KeyError) as error:
                problem='invalid diagnostic JSON: '+str(error)
        self.record(case.name,not problem,category='static_source',processes=[result],problem=problem,source=case.source,rules=case.rules)

    def source_case(self,case):
        if case.output is not None:
            wanted=oracle_output(case.source.decode('utf-8'))
            if wanted!=case.output:raise ValueError(case.name+': expected '+repr(case.output)+' but source oracle produced '+repr(wanted))
        if self.static_only:
            self.check_only(case)
            return
        self.source_test(case)
        if self.reference and case.output is not None:
            source,_=self.new_source(case.source)
            result=self.invoke(['reference',source])
            problem=self.process_problem(result)
            if not problem and (result.stdout!=case.output or result.stderr):problem='reference output differs from source oracle'
            self.record('reference_'+case.name,not problem,category='reference_execution',processes=[result],problem=problem,source=case.source,rules=case.rules)

    def runtime_boundaries(self):
        for case in runtime_cases()+data_runtime_cases():
            source,executable=self.new_source(case.source.encode())
            built=self.invoke(['build',source,'-o',executable])
            processes=[built];problem=self.process_problem(built)
            if not problem:
                env={key:value for key,value in self.environment.items() if not key.startswith('RAVA_')}
                env.update(case.environment)
                result=run_command([executable],cwd=source.parent,environment=env,timeout=self.timeout)
                processes.append(result);problem=self.process_problem(result,case.code)
                if not problem and (result.stdout!=case.output or case.message not in result.stderr):problem='bounded execution differs from expected result'
            if not problem:self.release_executable(executable)
            self.record(case.name,not problem,category='narrative_runtime',processes=processes,problem=problem,source=case.source.encode(),rules=('R036','R037','R039','R042','R043'))

    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():raise ValueError('provide the built compiler and matching runtime archive')
        cases=all_cases()
        if self.case_filter:cases=[case for case in cases if self.case_filter in case.name]
        if not cases:raise ValueError('filter matched no source cases')
        with tempfile.TemporaryDirectory(prefix='rava narrative qualification ') as folder:
            self.root=Path(folder)
            for case in cases:self.source_case(case)
            rng=random.Random(self.seed);families={}
            for index in range(self.generated):
                case,family=generated_case(rng,index);families[family]=families.get(family,0)+1
                self.source_case(case)
            if self.boundaries and not self.static_only:self.runtime_boundaries()
            if self.malformed:self.malformed_tests([case.source for case in cases if case.output is not None])
        report=self.write_report()
        report.update(narrative_source_cases=len(cases),generated_narrative_families=families,
            generated_arithmetic_cases=0,reference=self.reference and not self.static_only,
            static_only=self.static_only,boundaries=self.boundaries,case_filter=self.case_filter)
        self.report.write_text(json.dumps(report,indent=2,ensure_ascii=False)+'\n')
        return report


def main(arguments:Optional[Sequence[str]]=None)->int:
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--compiler',type=Path,required=True)
    parser.add_argument('--runtime',type=Path,required=True)
    parser.add_argument('--report',type=Path,required=True)
    parser.add_argument('--filter',default='')
    parser.add_argument('--reference',action='store_true')
    parser.add_argument('--static-only',action='store_true')
    parser.add_argument('--boundaries',action='store_true')
    parser.add_argument('--generated',type=int,default=70)
    parser.add_argument('--malformed',type=int,default=128)
    parser.add_argument('--seed',type=int,default=SEED)
    parser.add_argument('--timeout',type=float,default=90)
    options=parser.parse_args(arguments)
    if options.timeout<=0 or options.generated<0 or options.malformed<0:parser.error('timeout must be positive and case counts nonnegative')
    runner=NarrativeQualification(options.compiler,options.runtime,options.report,profile=PROFILE,
        generated=options.generated,malformed=options.malformed,seed=options.seed,timeout=options.timeout,
        case_filter=options.filter,reference=options.reference,static_only=options.static_only,boundaries=options.boundaries)
    try:report=runner.run()
    except (ValueError,OSError) as error:print(str(error),file=sys.stderr);return 2
    print(report['counts'])
    return 0 if report['success'] else 1


if __name__=='__main__':sys.exit(main())
