#!/usr/bin/env python3
"""M04 explicit lock lifecycle and module interface identity qualification."""
from __future__ import annotations
import argparse
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sys
import tempfile
from typing import List,Optional,Sequence,Tuple
from native_qualification import Qualification,ProcessResult,SEED,run_command
from package_acceptance import materialize,tree_snapshot,json_report
from package_cases import PROFILE,manifest,PackageCase
from package_identity_cases import baseline,identity_cases


class Failure(ValueError):
    pass


def module_identity(document: dict, name: str) -> Tuple[str,str]:
    """Read canonical module source/interface digests from a versioned lock."""
    modules=document.get('modules')
    item=modules.get(name) if isinstance(modules,dict) else None
    if not isinstance(item,dict):raise Failure('lock has no unique module identity for '+name)
    source=item.get('source_hash')
    interface=item.get('interface_hash')
    if not all(isinstance(x,str) and re.fullmatch('[0-9a-f]{64}',x) for x in [source,interface]):
        raise Failure('module source/interface digests must be SHA-256 hex')
    return source,interface


class LockQualification(Qualification):
    def __init__(self,*args,**kwargs):
        super().__init__(*args,**kwargs)
        self.commands=[];self.package=Path();self.case_root=Path()

    def command(self,args,expected=0,code=None):
        p=self.invoke(args);self.commands.append(p)
        problem=self.process_problem(p,expected)
        if problem:raise Failure(problem+': '+p.stderr[:400])
        if expected:
            report,problem=json_report(p,expected)
            if problem:raise Failure(problem)
            codes=[item.get('code','') for item in report['diagnostics']]
            if code is not None and code not in codes:raise Failure('expected '+code+', observed '+str(codes))
            if code is None and not any(value.startswith('E_LOCK') for value in codes):raise Failure('expected a lock-specific diagnostic, observed '+str(codes))
        return p

    def lock(self):
        p=self.command(['lock','--manifest',self.package/'rava.toml'])
        path=self.package/'rava.lock'
        if not path.is_file() or path.is_symlink():raise Failure('lock command must create a regular rava.lock')
        raw=path.read_bytes()
        try:document=json.loads(raw)
        except (ValueError,UnicodeError) as error:raise Failure('lock is not valid versioned JSON') from error
        if not isinstance(document,dict) or document.get('lock_version')!=1:raise Failure('lock must use format version 1')
        if str(self.case_root).encode() in raw:raise Failure('lock contains an absolute package location')
        if b'RAVA_QA_SENTINEL_CREDENTIAL_VALUE_73162' in raw:raise Failure('lock captured a credential value')
        return raw,document

    def checked(self,locked=False,expected=0):
        args=['check','--manifest',self.package/'rava.toml','--json']
        if locked:args.append('--locked')
        result=self.command(args,expected)
        if expected==0:
            _,problem=json_report(result,0)
            if problem:raise Failure(problem)
        return result

    def fixture(self):
        self._counter+=1;self.case_root=self.root/('lock '+str(self._counter).zfill(4))
        self.package,_=materialize(self.case_root,baseline());self.commands=[]

    def record_scenario(self,name,action):
        self.fixture();problem=''
        try:action()
        except (Failure,AssertionError,OSError,ValueError) as error:problem=str(error) or type(error).__name__
        self.record(name,not problem,category='package_lock',processes=self.commands,problem=problem,rules=('R065','R066','R071'))
        if problem:
            destination=self.report.parent/(self.report.stem+'-failures')/name
            shutil.copytree(self.case_root,destination,symlinks=True,dirs_exist_ok=True)
            self.results[-1]['failure_package']=str(destination/'package')

    def absent_and_create(self):
        before=tree_snapshot(self.package)
        self.checked();self.checked(locked=True,expected=1)
        assert tree_snapshot(self.package)==before,'checking absent lock changed the package'
        raw,document=self.lock();self.checked(locked=True)
        assert (self.package/'rava.lock').read_bytes()==raw
        self.lock();assert (self.package/'rava.lock').read_bytes()==raw,'unchanged lock update is nondeterministic'
        observed=tree_snapshot(self.package);observed.pop('rava.lock')
        assert observed==before,'lock command changed source files or retained temporary files'

    def stale_sources(self):
        raw,_=self.lock()
        source=self.package/'Library.rava';source.write_bytes(source.read_bytes()+b'\n# changed source\n')
        self.checked(expected=1);self.checked(locked=True,expected=1)
        assert (self.package/'rava.lock').read_bytes()==raw,'ordinary checks rewrote stale lock'
        revised,_=self.lock();assert revised!=raw,'source changes did not update lock'
        self.checked(locked=True)

    def stale_manifest(self):
        raw,_=self.lock();path=self.package/'rava.toml'
        path.write_text(path.read_text().replace('package-acceptance','renamed-package'))
        self.checked(expected=1);assert (self.package/'rava.lock').read_bytes()==raw
        updated,_=self.lock();assert updated!=raw
        self.checked(locked=True)

    def lock_relocation(self):
        raw,_=self.lock()
        relocated=self.case_root/'relocated package';shutil.copytree(self.package,relocated)
        original=self.package;self.package=relocated
        self.checked(locked=True);copied,_=self.lock();assert copied==raw,'relocation changed a relative lock identity'
        self.package=original
        assert (original/'rava.lock').read_bytes()==raw

    def malformed_lock(self):
        self.lock();path=self.package/'rava.lock';path.write_text('{ broken lock\n');before=path.read_bytes()
        self.checked(expected=1)
        assert path.read_bytes()==before,'malformed lock rewritten during check'

    def versioned_lock(self):
        _,data=self.lock();path=self.package/'rava.lock'
        field='lock_version' if 'lock_version' in data else None
        if field is None:raise Failure('lock has no explicit format version')
        data[field]=999999;path.write_text(json.dumps(data)+'\n');before=path.read_bytes()
        self.checked(expected=1);assert path.read_bytes()==before

    def symlink_lock(self):
        external=self.case_root/'external-lock-target';external.write_bytes(b'KEEP_EXTERNAL_LOCK_913')
        (self.package/'rava.lock').symlink_to('../external-lock-target')
        self.command(['lock','--manifest',self.package/'rava.toml','--json'],1)
        assert external.read_bytes()==b'KEEP_EXTERNAL_LOCK_913','lock writer followed and replaced symlink target'
        assert (self.package/'rava.lock').is_symlink(),'lock writer silently replaced symlink'

    def directory_lock(self):
        directory=self.package/'rava.lock';directory.mkdir();(directory/'keep').write_text('preserve')
        self.command(['lock','--manifest',self.package/'rava.toml','--json'],1)
        assert (directory/'keep').read_text()=='preserve'

    def credentials_are_not_read(self):
        path=self.package/'rava.toml'
        provider='[grants.speech]\nkind="provider"\noperations=["transcribe"]\nendpoints=["https://speech.example.invalid"]\ncredential_env="RAVA_QA_PRIVATE_TOKEN"\nmaximum_bytes=1024\ntimeout_nanoseconds=1000000\n'
        path.write_text(manifest({'Library':'Library.rava','Application':'Application.rava'},grants=provider,extra='[adapters.speech]\nimplementation="example"\nversion="1.0.0"\ngrant="speech"\n'))
        self.environment['RAVA_QA_PRIVATE_TOKEN']='RAVA_QA_SENTINEL_CREDENTIAL_VALUE_73162'
        try:
            raw,_=self.lock();self.checked(locked=True)
            self.environment['RAVA_QA_PRIVATE_TOKEN']='changed-sentinel-value'
            changed,_=self.lock();assert changed==raw,'credential contents changed package lock'
            for p in self.commands:assert 'RAVA_QA_SENTINEL_CREDENTIAL_VALUE_73162' not in p.stdout+p.stderr
        finally:self.environment.pop('RAVA_QA_PRIVATE_TOKEN',None)

    def concurrent_publication(self):
        args=[self.compiler,'lock','--manifest',self.package/'rava.toml','--json']
        with ThreadPoolExecutor(max_workers=2) as pool:
            processes=list(pool.map(lambda _:run_command(args,cwd=self.root,environment=self.environment,timeout=self.timeout),range(2)))
        self.commands.extend(processes)
        assert any(p.completed and p.returncode==0 for p in processes),'no concurrent lock writer succeeded'
        for p in processes:
            if not p.completed:raise Failure('concurrent lock writer failed to complete')
            if p.returncode:
                report,problem=json_report(p,1)
                if problem:raise Failure(problem)
                assert any(d.get('code','').startswith('E_LOCK') for d in report['diagnostics'])
        self.checked(locked=True);raw,_=self.lock();assert raw
        expected=set(baseline().files)|{'rava.lock'}
        assert {p.name for p in self.package.iterdir()}==expected,'concurrent writer left temporary files'

    def identity_case(self,case):
        before,data=self.lock();source,interface=module_identity(data,case.observed_module)
        module_path=case.observed_module.replace('.','/')+'.rava'
        revised_path=next((name for name,text in case.revised.files.items() if name.endswith('.rava') and ('domain '+case.observed_module+'\n') in text),module_path)
        assert source==hashlib.sha256(baseline().files[module_path].encode()).hexdigest(),'source digest differs from exact file bytes'
        for name,text in case.revised.files.items():
            path=self.package/name;path.parent.mkdir(parents=True,exist_ok=True);path.write_bytes(text.encode())
        self.checked(expected=1)
        after,revised=self.lock();new_source,new_interface=module_identity(revised,case.observed_module)
        assert (interface==new_interface)==case.interface_equal,'interface hash violates '+('stability' if case.interface_equal else 'invalidation')+' expectation'
        assert (source==new_source)==case.source_equal,'source hash does not track raw bytes'
        assert new_source==hashlib.sha256(case.revised.files[revised_path].encode()).hexdigest()
        assert after!=before
        self.checked(locked=True)

    def run(self):
        if not self.compiler.is_file() or not self.runtime.is_file():raise ValueError('compiler/runtime artifacts are missing')
        scenarios=[('lock_explicit_create_and_require',self.absent_and_create),('lock_stale_source_requires_refresh',self.stale_sources),('lock_stale_manifest_requires_refresh',self.stale_manifest),('lock_relative_relocation',self.lock_relocation),('lock_malformed_preserves_contents',self.malformed_lock),('lock_unknown_version_rejected',self.versioned_lock),('lock_symlink_preserves_external_target',self.symlink_lock),('lock_directory_preserves_contents',self.directory_lock),('lock_credentials_are_environment_names',self.credentials_are_not_read),('lock_concurrent_atomic_publication',self.concurrent_publication)]
        with tempfile.TemporaryDirectory(prefix='rava package identities ') as folder:
            self.root=Path(folder)
            for name,action in scenarios:self.record_scenario(name,action)
            for case in identity_cases():self.record_scenario(case.name,lambda c=case:self.identity_case(c))
        return self.write_report()


def main(arguments: Optional[Sequence[str]]=None) -> int:
    p=argparse.ArgumentParser(description=__doc__)
    for name in ['compiler','runtime','report']:p.add_argument('--'+name,type=Path,required=True)
    p.add_argument('--timeout',type=float,default=90);args=p.parse_args(arguments)
    if args.timeout<=0:p.error('timeout must be positive')
    runner=LockQualification(args.compiler,args.runtime,args.report,profile=PROFILE,timeout=args.timeout,seed=SEED,generated=0,malformed=0)
    try:r=runner.run()
    except (ValueError,OSError) as e:print(str(e),file=sys.stderr);return 2
    print(r['counts']);return 0 if r['success'] else 1

if __name__=='__main__':sys.exit(main())
