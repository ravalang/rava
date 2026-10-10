#!/usr/bin/env python3
"""Prepare or run independent M05 acceptance; native runs require explicit scheduling."""
from __future__ import annotations

import argparse
from collections import Counter
from dataclasses import asdict, replace
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import sys
import tempfile
from typing import Mapping, Optional, Sequence

from native_qualification import ProcessResult, Qualification, run_command
from m05_cases import Case, SEED, fixed_cases, generated_cases, obligations
from m05_temporal import temporal_cases, calendar_cases, approximate_cases, batch_cases
from m05_resources import ResourceCase, stream_cases, cell_cases, file_cases, lifecycle_cases, effect_cases, compound_cases
from m05_filesystem import Fixture, read_regular, sha256, tree_snapshot
from package_acceptance import json_report
from m05_host_cases import host_cases
from m05_bindings import verify_contract

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_DIAGNOSTICS = {'type': 'E_TYPE', 'effect': 'E_EFFECT'}
NATIVE_HEADERS = (b'\x7fELF', b'\xcf\xfa\xed\xfe', b'\xfe\xed\xfa\xcf',
                  b'\xce\xfa\xed\xfe', b'\xfe\xed\xfa\xce', b'\xca\xfe\xba\xbe', b'\xbe\xba\xfe\xca')


def file_hash(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024*1024), b''):
            digest.update(chunk)
    return digest.hexdigest()


def validate_output(result: ProcessResult, expected: str) -> str:
    problem = Qualification.process_problem(result)
    if not problem and (result.stdout != expected or result.stderr):
        problem = 'exact output mismatch: expected '+repr(expected)+', got '+repr(result.stdout[:200])
    return problem


def validate_diagnostic(result: ProcessResult, code: str, status: int = 1) -> str:
    problem = Qualification.diagnostic_problem(result, code, status)
    if problem:
        return problem
    codes = [item['code'] for item in json.loads(result.stderr)['diagnostics']]
    # A parse failure cannot establish the semantic rejection being tested.
    if code != 'E_PARSE' and 'E_PARSE' in codes:
        return 'semantic case also failed parsing'
    return ''


def validate_source_diagnostic(result, code, source):
    report, problem = json_report(result, 1)
    if problem:
        return problem
    wanted = [item for item in report['diagnostics'] if item.get('code') == code]
    if not wanted:
        return 'missing expected structured diagnostic '+code
    if any(item.get('code') == 'E_PARSE' for item in report['diagnostics']):
        return 'semantic rejection also failed parsing'
    raw = source.read_bytes()
    for item in wanted:
        if not item.get('source') or Path(item['source']).resolve() != source.resolve():
            return 'diagnostic source differs from original fixture'
        labels = item.get('labels', [])
        if not any(label.get('primary') for label in labels):
            return 'diagnostic has no primary source span'
        for label in labels:
            start, end = label.get('start'), label.get('end')
            if type(start) is not int or type(end) is not int or not 0 <= start <= end <= len(raw):
                return 'diagnostic span exceeds original source bytes'
            try:
                raw[:start].decode('utf-8'); raw[:end].decode('utf-8')
            except UnicodeDecodeError:
                return 'diagnostic span splits a UTF-8 scalar'
    return ''


def complete_results(expected: Sequence[str], results: Sequence[dict]) -> None:
    names = [result['name'] for result in results]
    if len(set(expected)) != len(expected):
        raise ValueError('duplicate expected result identities')
    if Counter(expected) != Counter(names):
        raise ValueError('missing, duplicated or unexpected results')
    if any(result.get('status') not in ('passed','failed','pending') for result in results):
        raise ValueError('invalid result status')


def atomic_json(path: Path, data: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode='w', encoding='utf-8', prefix=path.name+'.',
                                     suffix='.tmp', dir=path.parent, delete=False) as stream:
        temporary = Path(stream.name)
        json.dump(data, stream, indent=2, ensure_ascii=False)
        stream.write('\n')
    temporary.replace(path)


def corpus(generated=64, seed=SEED):
    source = (fixed_cases()+generated_cases(generated,seed)+temporal_cases(min(generated,32),seed)+
              calendar_cases()+approximate_cases()+batch_cases()+stream_cases()+lifecycle_cases()+effect_cases())
    resources = cell_cases()+file_cases()+compound_cases()
    names = [case.name for case in source]+[item.case.name for item in resources]
    if len(names) != len(set(names)):
        raise ValueError('duplicate corpus identity')
    return source, resources


def activate_milestone(cases, milestone):
    """Activate the semantic expectations recorded for an implemented milestone."""
    if milestone not in ('M05', 'M06'):
        raise ValueError('unknown acceptance milestone')
    activated = []
    result = []
    for case in cases:
        if milestone == 'M06' and case.later_milestone == 'M06':
            if not case.later_diagnostic:
                raise ValueError('missing recorded semantic expectation: ' + case.name)
            result.append(replace(case, diagnostic=case.later_diagnostic,
                                  diagnostic_key=None, verification_layer='semantic'))
            activated.append(case.name)
        else:
            result.append(case)
    return result, activated


def syntax_results(cases):
    sys.path.insert(0,str(ROOT/'docs/spec/v0.1/tools'))
    from check_spec import create_parser, parse_source
    parser=create_parser()
    results=[]
    for case in cases:
        result=dict(name=case.name+'/syntax',category='syntax',status='passed',
                    source_sha256=sha256(case.source.encode()),rules=list(case.rules),elaboration=case.elaboration)
        try:
            parse_source(parser,case.source)
        except Exception as error:
            result.update(status='failed',detail=str(error)[:1000])
        results.append(result)
    return results


class Runner:
    def __init__(self, compiler: Path, runtime: Path, compiler_sha256: str, runtime_sha256: str,
                 modes=('reference','native'), timeout=20.0, diagnostics=None):
        if timeout <= 0 or timeout > 120:
            raise ValueError('timeout must be in (0,120]')
        if not modes or set(modes)-{'reference','native'}:
            raise ValueError('invalid engine selection')
        self.compiler=compiler.resolve()
        self.runtime=runtime.resolve()
        self.hashes=dict(compiler_sha256=compiler_sha256,runtime_sha256=runtime_sha256)
        self.modes=tuple(modes)
        self.timeout=timeout
        self.diagnostics=dict(DEFAULT_DIAGNOSTICS)
        self.diagnostics.update(diagnostics or {})
        # Credentials and user configuration are unnecessary for owned local fixtures.
        self.environment={key:os.environ[key] for key in ('PATH','TMPDIR','SDKROOT','DEVELOPER_DIR') if key in os.environ}
        self.environment['RAVA_RUNTIME_LIB']=str(self.runtime)
        self.verify_pair()

    def verify_pair(self):
        for path,key in ((self.compiler,'compiler_sha256'),(self.runtime,'runtime_sha256')):
            if file_hash(path) != self.hashes[key]:
                raise ValueError('frozen artifact hash changed: '+key)

    def invoke(self,args,cwd,environment=None):
        return run_command(args,cwd=cwd,environment=environment or self.environment,
                           timeout=self.timeout,max_capture=1024*1024)

    def run_case(self,case: Case,mode: str,resource: Optional[ResourceCase] = None) -> dict:
        if mode not in self.modes:
            raise ValueError('execution mode was not selected: '+mode)
        self.verify_pair()
        processes=[]
        result=dict(name=case.name+'/'+mode,category='resource' if resource else 'source',mode=mode,
                    status='pending',rules=list(case.rules),source_sha256=sha256(case.source.encode()),**self.hashes)
        result['verification_layer'] = case.verification_layer
        if case.verification_layer == 'availability':
            result.update(category='availability', later_milestone=case.later_milestone,
                          later_diagnostic=case.later_diagnostic)
        diagnostic=case.diagnostic or self.diagnostics.get(case.name) or self.diagnostics.get(case.diagnostic_key or '')
        if case.diagnostic_key and not diagnostic:
            return dict(result,detail='unpublished diagnostic binding: '+case.diagnostic_key)
        launch_key=resource.launch_diagnostic if resource else ''
        if launch_key and launch_key not in self.diagnostics:
            return dict(result,detail='unpublished launch diagnostic binding: '+launch_key)
        launch_binding=self.diagnostics.get(launch_key) if launch_key else None
        if launch_binding is not None and (not isinstance(launch_binding, dict) or
                set(launch_binding) != {'code','status'} or type(launch_binding['status']) is not int):
            raise ValueError('launch binding requires exact code and exit status')
        with tempfile.TemporaryDirectory(prefix='m05-'+mode+'-') as temporary:
            root=Path(temporary)
            cwd=root/'foreign-cwd';cwd.mkdir()
            build_cwd=root/'compiler-cwd';build_cwd.mkdir()
            source=root/'program.rava';source.write_text(case.source,encoding='utf-8')
            selector=[str(source)]
            grants=[]
            fixture=None
            manifest=None
            if resource:
                fixture=Fixture.create(root/'owned')
                manifest=fixture.manifest(resource.persistence,resource.maximum)
                source=fixture.root/'main.rava'
                source.write_text('domain M05\n\n'+case.source,encoding='utf-8')
                with manifest.open('a') as stream:
                    stream.write('\n[modules]\n"M05" = "main.rava"\n'
                                 '\n[grants.state]\nkind = "state"\nmaximum_cells = 4096\n')
                selector=['--manifest',str(manifest),'--entry','M05.main']
                for grant in resource.grants: grants+=['--grant',grant]
                result['manifest_sha256']=file_hash(manifest)
            protected_snapshot=tree_snapshot(fixture.input) if fixture else None
            output_snapshot=tree_snapshot(fixture.output) if fixture else None
            result['source_sha256']=file_hash(source)
            check_selector=['--manifest',str(manifest)] if manifest else selector
            checked=self.invoke([self.compiler,'check',*check_selector,*(['--json'] if diagnostic else [])],build_cwd)
            processes.append(checked)
            problem=validate_source_diagnostic(checked,diagnostic,source) if diagnostic else Qualification.process_problem(checked)
            if fixture and (tree_snapshot(fixture.input)!=protected_snapshot or tree_snapshot(fixture.output)!=output_snapshot):
                problem='source check mutated application resources'
            environment=dict(self.environment)
            if resource: environment.update(dict(resource.environment))
            if not problem and not diagnostic and mode=='reference':
                ran=self.invoke([self.compiler,'reference',*selector,*grants,*(['--json'] if launch_key else [])],cwd,environment)
                processes.append(ran)
                problem=(validate_diagnostic(ran,launch_binding['code'],launch_binding['status']) if launch_key else
                         validate_output(ran,case.output if case.output is not None else ''))
            if not problem and not diagnostic and mode=='native':
                binary=root/'built-app'
                built=self.invoke([self.compiler,'build',*selector,'-o',binary],build_cwd)
                processes.append(built)
                problem=Qualification.process_problem(built)
                if fixture and (tree_snapshot(fixture.input)!=protected_snapshot or tree_snapshot(fixture.output)!=output_snapshot):
                    problem='build mutated application resources'
                if not problem:
                    if not binary.is_file(): problem='successful build produced no executable'
                    else:
                        with binary.open('rb') as stream:
                            if stream.read(4) not in NATIVE_HEADERS: problem='artifact is not a native executable'
                if not problem:
                    relocated=root/'relocated';relocated.mkdir()
                    runnable=relocated/'application';binary.rename(runnable)
                    result['binary_sha256']=file_hash(runnable)
                    native_env={key:value for key,value in environment.items() if not key.startswith('RAVA_')}
                    native_env['PATH']='/usr/bin:/bin'
                    if resource: native_env.update(dict(resource.environment))
                    if launch_key: native_env['RAVA_DIAGNOSTICS_FORMAT']='json'
                    args=[runnable]
                    if manifest and not resource.no_launch_manifest: args+=['--manifest',manifest,*grants]
                    ran=self.invoke(args,cwd,native_env)
                    processes.append(ran)
                    problem=(validate_diagnostic(ran,launch_binding['code'],launch_binding['status']) if launch_key else
                             validate_output(ran,case.output if case.output is not None else ''))
            if fixture:
                try:
                    if tree_snapshot(fixture.input)!=protected_snapshot:
                        raise AssertionError('application changed read-only input fixture')
                    if resource.preserve_existing: fixture.preserved()
                    elif read_regular(fixture.outside/'sentinel') != fixture.sentinel:
                        raise AssertionError('outside sentinel changed')
                    if not problem and resource.expected_file:
                        actual=read_regular(fixture.output/resource.expected_file)
                        if actual != resource.expected_content:
                            raise AssertionError('actual bytes differ from receipt/source oracle')
                        result['published_sha256']=sha256(actual)
                        result['published_bytes']=len(actual)
                    # Publication may only create the explicitly declared destination.
                    known={'nested','existing','escape'}
                    if resource.expected_file: known.add(resource.expected_file)
                    observed={str(path.relative_to(fixture.output)) for path in fixture.output.rglob('*')}
                    if observed-known: raise AssertionError('unexpected publication or staging residue: '+repr(observed-known))
                except (AssertionError,ValueError,OSError) as error:
                    problem=str(error)
            if file_hash(source) != result['source_sha256']:
                problem='execution changed source fixture'
            if manifest and file_hash(manifest) != result['manifest_sha256']:
                problem='execution changed launch manifest'
            self.verify_pair()
            if problem:
                result['failure_source']=source.read_text(encoding='utf-8')
            result.update(status='failed' if problem else 'passed',detail=problem,
                          duration_seconds=sum(p.duration_seconds for p in processes),
                          processes=[asdict(p) for p in processes])
        return result


def main(arguments=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--report',type=Path,required=True)
    parser.add_argument('--generated',type=int,default=64)
    parser.add_argument('--milestone',choices=('M05','M06'),default='M05')
    parser.add_argument('--seed',type=int,default=SEED)
    parser.add_argument('--compiler',type=Path)
    parser.add_argument('--runtime',type=Path)
    parser.add_argument('--compiler-sha256')
    parser.add_argument('--runtime-sha256')
    parser.add_argument('--mode',choices=('prepare','reference','both'),default='prepare')
    parser.add_argument('--native-scheduled',action='store_true')
    parser.add_argument('--diagnostics',type=Path,help='explicit semantic-key to published diagnostic-code JSON')
    parser.add_argument('--contract',type=Path)
    parser.add_argument('--timeout',type=float,default=20)
    parser.add_argument('--case',default='')
    parser.add_argument('--case-list',default='',help='comma-separated exact case names')
    opts=parser.parse_args(arguments)
    if not 0 <= opts.generated <= 4096: parser.error('generated must be in 0..4096')
    if opts.mode=='both' and not opts.native_scheduled:
        parser.error('native campaigns require --native-scheduled from coordinator')
    if opts.mode!='prepare' and not all((opts.compiler,opts.runtime,opts.compiler_sha256,opts.runtime_sha256,opts.contract)):
        parser.error('execution requires the published contract and frozen compiler/runtime paths and SHA256 hashes')
    contract_problems=verify_contract(json.loads(opts.contract.read_text())) if opts.contract else []
    sources,resources=corpus(opts.generated,opts.seed)
    sources,activated=activate_milestone(sources,opts.milestone)
    if opts.case_list:
        wanted=set(opts.case_list.split(','))
        available={case.name for case in sources}|{resource.case.name for resource in resources}
        if wanted-available: parser.error('unknown case names: '+', '.join(sorted(wanted-available)))
        sources=[case for case in sources if case.name in wanted]
        resources=[resource for resource in resources if resource.case.name in wanted]

    sources=[case for case in sources if opts.case in case.name]
    resources=[item for item in resources if opts.case in item.case.name]
    if not sources and not resources: parser.error('empty case selection')
    results=syntax_results(sources+[item.case for item in resources])
    expected=[result['name'] for result in results]
    modes=() if opts.mode=='prepare' else ('reference',) if opts.mode=='reference' else ('reference','native')
    if modes and contract_problems:
        parser.error('published bindings changed: '+', '.join(contract_problems))
    if modes and any(result['status']=='failed' for result in results):
        parser.error('source corpus failed canonical parsing; runtime campaign withheld')
    if modes:
        diagnostics=json.loads(opts.diagnostics.read_text()) if opts.diagnostics else {}
        runner=Runner(opts.compiler,opts.runtime,opts.compiler_sha256,opts.runtime_sha256,modes,opts.timeout,diagnostics)
        for case,resource in [(case,None) for case in sources]+[(item.case,item) for item in resources]:
            for mode in modes:
                if resource and mode not in resource.modes:
                    continue
                expected.append(case.name+'/'+mode)
                result=runner.run_case(case,mode,resource)
                results.append(result)
                if result['status']!='passed': print(result['name']+': '+result['status']+' '+result.get('detail',''),flush=True)
    complete_results(expected,results)
    counts=dict(Counter(result['status'] for result in results))
    report=dict(date=datetime.now(timezone.utc).isoformat(),profile='m05-independent-acceptance',seed=opts.seed,
                mode=opts.mode,counts=counts,results=results,obligations=obligations(),
                case_count=len(sources)+len(resources),runtime_attempted=bool(modes),
                runtime_validated=bool(modes) and counts.get('failed',0)==0 and counts.get('pending',0)==0,
                host_scenario_catalog=host_cases(),
                host_verification_source="Cargo host and runtime integration tests",
                success=bool(results) and not contract_problems and counts.get('failed',0)==0 and counts.get('pending',0)==0,
                contract_binding_problems=contract_problems,
                scope="M05 source syntax, static diagnostics and selected execution engines",
                contract_sha256=file_hash(opts.contract) if opts.contract else None,
                provisional_bindings=['resource/serialization/launch diagnostic identifiers pending publication'],
                coordinator_evidence=['Cargo xtask verify','native/reference frozen campaigns','Rust host fault and race tests'])
    report['selected_milestone'] = opts.milestone
    report['activated_expectations'] = [name for name in activated if any(c.name == name for c in sources)]
    report['execution_layers'] = {
        layer: dict(Counter(result['status'] for result in results
                            if result.get('verification_layer') == layer))
        for layer in ('semantic', 'availability')}
    report['deferred_semantic_expectations'] = [
        dict(name=case.name, milestone=case.later_milestone, diagnostic=case.later_diagnostic)
        for case in sources if case.later_milestone]
    atomic_json(opts.report,report)
    print(json.dumps({key:report[key] for key in ('mode','case_count','counts','success','scope')}))
    return 0 if report['success'] else 1


if __name__=='__main__':
    raise SystemExit(main())
