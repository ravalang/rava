#!/usr/bin/env python3
"""Source checks and reference-only qualification of a frozen early pure subset."""
from __future__ import annotations

import argparse
from collections import Counter
from dataclasses import asdict
import json
from pathlib import Path
import re

from m05_acceptance import (Runner, atomic_json, corpus, file_hash, complete_results,
                            syntax_results)
from m05_bindings import verify_contract
from native_qualification import run_command

PURE_HELPERS = frozenset(('as natural', 'as number', 'size', 'index'))
CALL = re.compile(r'\bcall\s+([a-z_][a-z_0-9]*(?:\s+[a-z_][a-z_0-9]*)*)\s*\(')
LITERAL = re.compile(r'\b[0-9][0-9_]* (?:nano|micro|milli)?seconds?\b|\b[0-9][0-9_]* (?:minutes?|hours?|days?|weeks?)\b')
STRING_COMMENT = re.compile(r'"(?:[^"\\]|\\.)*"|#[^\r\n]*')


def called_operations(source):
    source=STRING_COMMENT.sub('""',source)
    matches=list(CALL.finditer(source))
    operations=set(' '.join(match.group(1).split()) for match in matches)
    if {match.start() for match in re.finditer(r'\bcall\b',source)} != {match.start() for match in matches}:
        operations.add('<unrecognized call spelling>')
    return operations


def select_cases(cases, pure_operations):
    allowed=set(pure_operations)|PURE_HELPERS
    selected=[]
    excluded=[]
    for case in cases:
        operations=called_operations(case.source)
        unknown=operations-allowed
        has_duration=bool(LITERAL.search(STRING_COMMENT.sub('""',case.source)))
        companion=case.elaboration=='pure String baseline control' and not operations
        if unknown or not (operations & set(pure_operations) or has_duration or companion):
            excluded.append(dict(name=case.name,operations=sorted(operations),
                                 reason='unapproved operations: '+', '.join(sorted(unknown)) if unknown
                                 else 'outside published pure operation subset'))
        else:
            selected.append(case)
    return selected,excluded


def run(pair, contract_path, report_path, generated=64, seed=20260920, timeout=10, suite='corpus'):
    pair=pair.resolve();report_path=report_path.resolve()
    if report_path.exists():
        raise ValueError('early report already exists; choose a new evidence name')
    evidence=report_path.with_suffix('')
    evidence.mkdir(parents=True,exist_ok=False)
    harness_hashes={str(path):file_hash(path) for path in sorted(Path(__file__).parent.glob('m05_*.py'))}
    identity_bytes=(pair/'identity.json').read_bytes()
    contract_bytes=contract_path.read_bytes()
    (evidence/'identity.json').write_bytes(identity_bytes)
    (evidence/'contract.json').write_bytes(contract_bytes)
    identity=json.loads(identity_bytes)
    contract=json.loads(contract_bytes)
    problems=verify_contract(contract)
    if problems:
        raise ValueError('published syntax bindings differ: '+repr(problems))
    if not identity.get('pure_operations'):
        raise ValueError('frozen pair has no pure operation allowlist')
    sources,resources=corpus(generated,seed)
    if suite=='edges':
        from m05_pure_edges import pure_edge_cases
        sources=pure_edge_cases()
    cases,excluded=select_cases(sources,identity['pure_operations'])
    if not cases:
        raise ValueError('empty pure selection')
    runner=Runner(pair/'rava',pair/'librava_runtime.a',identity['artifacts']['rava'],
                  identity['artifacts']['librava_runtime.a'],('reference',),timeout)
    cli=[]
    for argument in ('--version','--help'):
        observation=run_command([runner.compiler,argument],cwd=evidence,
                                environment=runner.environment,timeout=timeout,max_capture=65536)
        cli.append(asdict(observation))
    parser_results=syntax_results(cases)
    if any(result['status']!='passed' for result in parser_results):
        atomic_json(report_path,dict(status='canonical-syntax-failed',results=parser_results))
        return 1
    inputs=[];results=[]
    for index,case in enumerate(cases):
        source_path=evidence/(str(index).zfill(4)+'-'+case.name[:90]+'.rava')
        source_path.write_text(case.source,encoding='utf-8')
        inputs.append(dict(name=case.name,path=str(source_path),sha256=file_hash(source_path),
                           operations=sorted(called_operations(case.source)),expected_output=case.output,
                           expected_diagnostic=case.diagnostic or runner.diagnostics.get(case.diagnostic_key or ''),
                           diagnostic_key=case.diagnostic_key))
        result=runner.run_case(case,'reference')
        result['retained_source']=str(source_path)
        result['identity_sha256']=file_hash(evidence/'identity.json')
        result['contract_sha256']=file_hash(evidence/'contract.json')
        result['phase']=('diagnostic' if case.diagnostic_key or case.diagnostic else
                         'reference' if len(result.get('processes',[]))>1 else 'check')
        results.append(result)
        if result['status']!='passed' or (index+1)%50==0:
            print(str(index+1)+'/'+str(len(cases))+' '+case.name+': '+result['status']+' '+result.get('detail',''),flush=True)
    complete_results([case.name+'/reference' for case in cases],results)
    runner.verify_pair()
    if (pair/'identity.json').read_bytes()!=identity_bytes:
        raise ValueError('frozen identity changed during campaign')
    counts=dict(Counter(result['status'] for result in results))
    report=dict(status='EARLY_REFERENCE_COMPLETE',scope='published pure subset; reference only',
                pair=str(pair),harness_sha256=harness_hashes,identity_sha256=file_hash(evidence/'identity.json'),
                contract_sha256=file_hash(evidence/'contract.json'),artifact_hashes=identity['artifacts'],
                seed=seed,generated=generated,suite=suite,case_count=len(cases),counts=counts,
                source_check_count=sum(bool(result.get('processes')) for result in results),
                reference_execution_count=sum(result['phase']=='reference' for result in results),
                diagnostic_map_missing=[result['name'] for result in results if result['status']=='pending'],
                pure_operations=identity['pure_operations'],excluded_source_cases=excluded,
                excluded_resource_case_count=len(resources),inputs=inputs,results=results,
                canonical_syntax=parser_results,cli_observations=cli,
                success=counts.get('failed',0)==0 and counts.get('pending',0)==0,
                native_executed=False,full_m05_accepted=False)
    atomic_json(report_path,report)
    print(json.dumps({key:report[key] for key in ('status','case_count','counts','source_check_count','reference_execution_count')}))
    return 0 if report['success'] else 1


def main(arguments=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--pair',type=Path,required=True)
    parser.add_argument('--contract',type=Path,required=True)
    parser.add_argument('--report',type=Path,required=True)
    parser.add_argument('--generated',type=int,default=64)
    parser.add_argument('--seed',type=int,default=20260920)
    parser.add_argument('--timeout',type=float,default=10)
    parser.add_argument('--suite',choices=('corpus','edges'),default='corpus')
    args=parser.parse_args(arguments)
    return run(args.pair,args.contract,args.report,args.generated,args.seed,args.timeout,args.suite)


if __name__=='__main__':
    raise SystemExit(main())
