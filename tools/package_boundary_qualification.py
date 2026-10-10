#!/usr/bin/env python3
"""Bounded package input handling and once-only initialization checks."""
from __future__ import annotations
import argparse
from dataclasses import asdict,replace
import json
import os
from pathlib import Path
import random
import shutil
import sys
import tempfile
from typing import Optional,Sequence
from native_qualification import Qualification,SEED,run_command
from package_acceptance import PackageQualification,materialize,tree_snapshot,json_report
from package_cases import PackageCase,PROFILE,domain,package
from package_boundaries import budget_cases,once_only_case,once_only_limits
from control_qualification import function


class BoundaryQualification(PackageQualification):
    def fresh(self,case: Optional[PackageCase]=None):
        self._counter+=1
        parent=self.root/('boundary '+str(self._counter).zfill(4))
        if case is None:case=package('input',{'Application':domain('Application',function('return 42'))},output='42\n')
        folder,before=materialize(parent,case)
        return folder,before

    def input_test(self,name,data: bytes,*,target='rava.toml',limit_code: Optional[str]=None):
        folder,_=self.fresh();path=folder/target;path.write_bytes(data)
        before=tree_snapshot(folder)
        result=self.invoke(['check','--manifest',folder/'rava.toml','--json'],timeout=min(self.timeout,10))
        report,problem=json_report(result,1)
        if not problem and limit_code and not any(d.get('code')==limit_code for d in report['diagnostics']):problem='expected '+limit_code
        if not problem and tree_snapshot(folder)!=before:problem='invalid input check changed package files'
        self.record(name,not problem,category='package_input_boundary',processes=[result],problem=problem,rules=('R065','R071'))
        self.results[-1]['input_bytes']=len(data)
        if report:self.results[-1]['diagnostic_codes']=[d.get('code') for d in report['diagnostics']]

    def named_pipe(self,target: str):
        folder,_=self.fresh();path=folder/target
        if path.exists():path.unlink()
        os.mkfifo(path)
        before=tree_snapshot(folder)
        # A special input must be rejected before a blocking file read.
        result=self.invoke(['check','--manifest',folder/'rava.toml','--json'],timeout=min(self.timeout,3))
        report,problem=json_report(result,1)
        if not problem and tree_snapshot(folder)!=before:problem='special-input check changed package files'
        self.record('package_fifo_'+target.replace('.','_'),not problem,category='package_input_boundary',processes=[result],problem=problem,rules=('R065','R071'))
        if report:self.results[-1]['diagnostic_codes']=[d.get('code') for d in report['diagnostics']]

    def constant_once(self):
        case=once_only_case();folder,before=materialize(self.root/'initialization',case);processes=[];problem=''
        limits=once_only_limits();env=dict(self.environment);env.update(limits)
        result=self.invoke(['check','--manifest',folder/'rava.toml','--json']);processes.append(result)
        _,problem=json_report(result,0)
        if not problem:
            result=self.invoke(['reference','--manifest',folder/'rava.toml'],environment=env);processes.append(result)
            problem=self.process_problem(result)
            if not problem and (result.stdout!=case.output or result.stderr):problem='once-only initializer produced the wrong bounded reference result'
        if not problem and self.native:
            binary=folder.parent/'native-once'
            result=self.invoke(['build','--manifest',folder/'rava.toml','-o',binary]);processes.append(result);problem=self.process_problem(result)
            if not problem:
                result=run_command([binary],cwd=folder,environment=env,timeout=self.timeout);processes.append(result);problem=self.process_problem(result)
                if not problem and (result.stdout!=case.output or result.stderr):problem='once-only initializer produced the wrong bounded native result'
            if binary.exists():binary.unlink()
        if not problem and tree_snapshot(folder.parent)!=before:problem='initialization checks changed source files'
        self.record(case.name,not problem,category='package_initialization',processes=processes,problem=problem,rules=('R019','R065','R066'))
        self.results[-1]['limits']=limits
        if problem:
            out=self.report.parent/(self.report.stem+'-failures')/case.name;shutil.copytree(folder,out,dirs_exist_ok=True)
            self.results[-1]['failure_package']=str(out)

    def stable_diagnostics(self):
        case=package('diagnostics',{
            'Zebra':domain('Zebra',function('return true',name='bad')),
            'Alpha':domain('Alpha','# café 😀\n'+function('return false',name='bad')),
            'Application':domain('Application',function('return 42'))})
        folder,before=materialize(self.root/'ordered diagnostics',case)
        records=[];processes=[];problem=''
        for index in range(3):
            if index==2:
                text=(folder/'rava.toml').read_text();prefix,rows=text.split('[modules]\n')
                (folder/'rava.toml').write_text(prefix+'[modules]\n'+'\n'.join(reversed([x for x in rows.splitlines() if x]))+'\n')
            result=self.invoke(['check','--manifest',folder/'rava.toml','--json']);processes.append(result)
            report,problem=json_report(result,1)
            if problem:break
            records.append(report['diagnostics'])
        if not problem and records[0]!=records[1]:problem='unchanged package diagnostics are nondeterministic'
        if not problem and records[0]!=records[2]:problem='manifest mapping order changed source diagnostics'
        self.record('package_diagnostics_stable_under_mapping_order',not problem,category='package_diagnostics',processes=processes,problem=problem,rules=('R065','R071'))

    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():raise ValueError('compiler/runtime artifacts are missing')
        with tempfile.TemporaryDirectory(prefix='rava package boundaries ') as directory:
            self.root=Path(directory)
            for case in budget_cases():self.package_case(case)
            self.constant_once();self.stable_diagnostics()
            for target in ['rava.toml','Application.rava','rava.lock']:self.named_pipe(target)
            fixed=[('empty',b''),('utf8',b'\xff\xfe\xff'),('nul',b'\x00'*64),('missing_close',b'[project\n'),('nested',b'['*2048),('duplicate',b'name="a"\nname="b"\n')]
            for name,data in fixed:self.input_test('manifest_malformed_'+name,data)
            self.input_test('module_invalid_utf8',b'domain Application\n\xff\n',target='Application.rava')
            # The manifest contributes to the aggregate package source limit.
            self.input_test('manifest_source_size_limit',b'#'+b'x'*(16*1024*1024))
            rng=random.Random(self.seed)
            for index in range(self.malformed):
                data=bytes(rng.randrange(0,256) for _ in range(rng.randrange(0,2048)))
                self.input_test('manifest_generated_malformed_'+str(index).zfill(4),data)
        return self.write_report()


def main(arguments:Optional[Sequence[str]]=None)->int:
    p=argparse.ArgumentParser(description=__doc__)
    for name in ['compiler','runtime','report']:p.add_argument('--'+name,type=Path,required=True)
    p.add_argument('--timeout',type=float,default=90);p.add_argument('--malformed',type=int,default=64);p.add_argument('--seed',type=int,default=SEED);p.add_argument('--native',action='store_true')
    args=p.parse_args(arguments)
    if args.timeout<=0 or args.malformed<0:p.error('timeout must be positive and malformed must be nonnegative')
    runner=BoundaryQualification(args.compiler,args.runtime,args.report,profile=PROFILE,timeout=args.timeout,seed=args.seed,generated=0,malformed=args.malformed,native=args.native)
    try:r=runner.run()
    except (ValueError,OSError) as e:print(str(e),file=sys.stderr);return 2
    print(r['counts']);return 0 if r['success'] else 1

if __name__=='__main__':sys.exit(main())
