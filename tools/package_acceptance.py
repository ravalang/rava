#!/usr/bin/env python3
"""M04 package, original-source diagnostic and canonical syntax qualification."""
from __future__ import annotations
import argparse
from dataclasses import asdict
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import random
import re
import shutil
import sys
import tempfile
from typing import Dict, List, Mapping, Optional, Sequence, Tuple
from native_qualification import Qualification, ProcessResult, SEED, run_command
from package_cases import PackageCase, PROFILE, all_package_cases, generated_package

ROOT=Path(__file__).resolve().parent.parent


def safe_path(root: Path, relative: str) -> Path:
    path=PurePosixPath(relative)
    if not relative or path.is_absolute() or '..' in path.parts or '\x00' in relative:
        raise ValueError('fixture file path must be relative and remain in its owned directory')
    return root.joinpath(*path.parts)


def materialize(parent: Path, case: PackageCase) -> Tuple[Path,Dict[str,str]]:
    """Build a fixture with all external targets confined to its own parent."""
    parent.mkdir(parents=True,exist_ok=False)
    package=parent/'package';package.mkdir()
    for name,text in case.external_files.items():
        path=safe_path(parent,name);path.parent.mkdir(parents=True,exist_ok=True)
        with path.open('xb') as out:out.write(text.encode('utf-8'))
    for name,text in case.files.items():
        path=safe_path(package,name);path.parent.mkdir(parents=True,exist_ok=True)
        with path.open('xb') as out:out.write(text.encode('utf-8'))
    for name in case.directories:safe_path(package,name).mkdir(parents=True,exist_ok=False)
    for name,target in case.symlinks:
        path=safe_path(package,name);path.parent.mkdir(parents=True,exist_ok=True)
        resolved=(path.parent/target).resolve()
        if resolved!=parent.resolve() and parent.resolve() not in resolved.parents:
            raise ValueError('fixture symlink target must remain in its owned parent')
        path.symlink_to(target)
    for name,target in case.hardlinks:
        path=safe_path(package,name);path.parent.mkdir(parents=True,exist_ok=True)
        os.link(safe_path(package,target),path)
    return package,tree_snapshot(parent)


def tree_snapshot(root: Path) -> Dict[str,str]:
    snapshot={}
    for path in sorted(root.rglob('*')):
        name=path.relative_to(root).as_posix()
        if path.is_symlink():snapshot[name]='symlink:'+os.readlink(path)
        elif path.is_file():snapshot[name]='sha256:'+hashlib.sha256(path.read_bytes()).hexdigest()
        elif path.is_dir():snapshot[name]='directory'
        else:snapshot[name]='special'
    return snapshot


def json_report(process: ProcessResult, expected_status: int) -> Tuple[Optional[dict],str]:
    problem=Qualification.process_problem(process,expected_status)
    if problem:return None,problem
    channels=[text for text in (process.stdout,process.stderr) if text.strip()]
    if len(channels)!=1:return None,'expected one structured JSON output channel'
    try:report=json.loads(channels[0])
    except (ValueError,TypeError):return None,'invalid diagnostic JSON'
    if not isinstance(report,dict):return None,'diagnostic JSON must be an object'
    if report.get('success') is not (expected_status==0):
        return None,'diagnostic success field differs from process exit'
    diagnostics=report.get('diagnostics')
    if not isinstance(diagnostics,list):return None,'diagnostic list is missing'
    if expected_status and not diagnostics:return None,'failed check has no diagnostics'
    return report,''


def check_diagnostic(case: PackageCase, report: dict, package: Path) -> str:
    wanted=[item for item in report['diagnostics'] if item.get('code')==case.diagnostic]
    if not wanted:return 'expected diagnostic '+str(case.diagnostic)
    if case.diagnostic_file:
        path=safe_path(package,case.diagnostic_file).resolve()
        suitable=[]
        for item in wanted:
            source=item.get('source')
            if source and Path(source).resolve()==path:suitable.append(item)
        if not suitable:return 'diagnostic must identify original module '+case.diagnostic_file
        if case.diagnostic_token:
            text=case.files[case.diagnostic_file].encode('utf-8');needle=case.diagnostic_token.encode('utf-8')
            offset=text.index(needle)
            if not any(any(label.get('primary') and label.get('start')==offset and label.get('end')==offset+len(needle)
                           for label in item.get('labels',[])) for item in suitable):
                return 'diagnostic span must select the original module token'
    return ''


class PackageQualification(Qualification):
    def __init__(self,*args,native: bool=False,reference: bool=False,syntax: bool=False,
                 case_filter: str='',**kwargs):
        super().__init__(*args,**kwargs)
        self.native=native;self.reference=reference;self.syntax=syntax;self.case_filter=case_filter

    def package_case(self,case: PackageCase) -> None:
        self._counter+=1;parent=self.root/('package '+str(self._counter).zfill(4))
        package,before=materialize(parent,case)
        manifest=package/case.manifest_path
        args=['check','--manifest',manifest,'--json']
        checked=self.invoke(args);processes=[checked]
        expected=case.status if case.diagnostic and case.phase=='check' else 0
        report,problem=json_report(checked,expected)
        if not problem and expected:problem=check_diagnostic(case,report,package)
        if not problem and case.diagnostic and case.phase=='run':
            arguments=['run','--manifest',manifest,'--json']
            if case.entry:arguments+=['--entry',case.entry]
            result=self.invoke(arguments);processes.append(result)
            report,problem=json_report(result,case.status)
            if not problem:problem=check_diagnostic(case,report,package)
        if not problem and tree_snapshot(parent)!=before:problem='package checking changed its source or created an implicit lock'
        if not problem and not case.diagnostic and case.output is not None:
            if self.reference:
                arguments=['reference','--manifest',manifest]
                if case.entry:arguments+=['--entry',case.entry]
                result=self.invoke(arguments);processes.append(result)
                problem=self.process_problem(result)
                if not problem and (result.stdout!=case.output or result.stderr):problem='reference result differs from package expectation'
            if not problem and self.native:
                executable=parent/'native application'
                arguments=['build','--manifest',manifest,'-o',executable]
                if case.entry:arguments+=['--entry',case.entry]
                result=self.invoke(arguments);processes.append(result);problem=self.process_problem(result)
                if not problem and not executable.is_file():problem='package build produced no executable'
                if not problem:
                    with executable.open('rb') as stream:header=stream.read(4)
                    if header not in [b'\x7fELF',b'\xcf\xfa\xed\xfe',b'\xfe\xed\xfa\xcf',b'\xce\xfa\xed\xfe',b'\xfe\xed\xfa\xce',b'\xca\xfe\xba\xbe',b'\xbe\xba\xfe\xca']:
                        problem='package build has no native executable header'
                if not problem:
                    relocated=parent/'relocated';relocated.mkdir();app=relocated/'app';executable.rename(app)
                    env={k:v for k,v in self.environment.items() if not k.startswith('RAVA_')};env['PATH']='/usr/bin:/bin'
                    result=run_command([app],cwd=relocated,environment=env,timeout=self.timeout);processes.append(result)
                    problem=self.process_problem(result)
                    if not problem and (result.stdout!=case.output or result.stderr):problem='relocated native result differs from package expectation'
                    app.unlink();relocated.rmdir()
        after=tree_snapshot(parent)
        if not problem and after!=before:problem='package execution or build changed its source files'
        self.record(case.name,not problem,category='package_source',processes=processes,problem=problem,
                    source=case.files[case.manifest_path].encode(),rules=case.rules)
        self.results[-1]['input_hashes']={name:hashlib.sha256(text.encode()).hexdigest() for name,text in case.files.items()}
        self.results[-1]['expected_diagnostic']=case.diagnostic
        self.results[-1]['mode']={'native':self.native,'reference':self.reference}
        if problem:
            failure=self.report.parent/(self.report.stem+'-failures')/case.name
            shutil.copytree(parent,failure,symlinks=True,dirs_exist_ok=True)
            self.results[-1]['failure_package']=str(failure/'package')

    def syntax_corpus(self) -> None:
        spec=ROOT/'docs/spec/v0.1';cases=[]
        for directory,accept in [('examples',True),('conformance/static-negative',True),('conformance/syntax-negative',False)]:
            for path in sorted((spec/directory).glob('*.rava')):
                cases.append((str(path.relative_to(spec)),path.read_bytes(),accept))
        for path in sorted(spec.glob('*.md')):
            for index,source in enumerate(re.findall(r'^```rava\n(.*?)^```\s*$',path.read_text(),re.M|re.S),1):
                cases.append((path.name+'-'+str(index),source.encode(),True))
        for case in json.loads((spec/'conformance/lexical-cases.json').read_text()):
            cases.append(('lexical-'+case['name'],case['source'].encode(),case['accept']))
        for name,source,accept in cases:
            path,_=self.new_source(source)
            result=self.invoke(['parse',path,'--json'])
            report,problem=json_report(result,0 if accept else 1)
            if not problem and path.read_bytes()!=source:problem='syntax check changed source bytes'
            self.record('syntax_'+name,not problem,category='canonical_syntax',processes=[result],problem=problem,source=source,rules=('R007','R008','R065','R071'))

    def run(self) -> dict:
        if not self.compiler.is_file() or not self.runtime.is_file():raise ValueError('compiler and runtime must be existing files')
        selected=all_package_cases()
        if self.case_filter:selected=[case for case in selected if self.case_filter in case.name]
        if not selected:raise ValueError('case filter matched no package cases')
        with tempfile.TemporaryDirectory(prefix='rava package qualification ') as folder:
            self.root=Path(folder)
            for case in selected:self.package_case(case)
            if not self.case_filter:
                rng=random.Random(self.seed)
                for index in range(self.generated):self.package_case(generated_package(rng,index))
                if self.syntax:self.syntax_corpus()
        report=self.write_report()
        report.update(package_cases=len(selected),generated_packages=self.generated,native=self.native,reference=self.reference,syntax=self.syntax,case_filter=self.case_filter)
        self.report.write_text(json.dumps(report,indent=2,ensure_ascii=False)+'\n')
        return report


def main(arguments: Optional[Sequence[str]]=None) -> int:
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ['compiler','runtime','report']:parser.add_argument('--'+name,type=Path,required=True)
    parser.add_argument('--generated',type=int,default=0);parser.add_argument('--seed',type=int,default=SEED)
    parser.add_argument('--timeout',type=float,default=90);parser.add_argument('--case',default='')
    for name in ['native','reference','syntax']:parser.add_argument('--'+name,action='store_true')
    opts=parser.parse_args(arguments)
    if opts.timeout<=0 or opts.generated<0:parser.error('timeout must be positive and generated must be nonnegative')
    runner=PackageQualification(opts.compiler,opts.runtime,opts.report,profile=PROFILE,timeout=opts.timeout,seed=opts.seed,generated=opts.generated,malformed=0,native=opts.native,reference=opts.reference,syntax=opts.syntax,case_filter=opts.case)
    try:report=runner.run()
    except (ValueError,OSError) as error:print(str(error),file=sys.stderr);return 2
    print(report['counts']);return 0 if report['success'] else 1

if __name__=='__main__':sys.exit(main())
