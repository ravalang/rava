#!/usr/bin/env python3
"""Routine M04 package execution, privacy, initialization and catalog gate."""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import sys
import tempfile
from native_smoke import cargo_artifacts
from native_qualification import SEED
from package_acceptance import PackageQualification
from package_cases import all_package_cases,PROFILE
from package_catalog_contract import validate_catalog_descriptors


def smoke_cases():
    names={'private_function_access','private_function_reference_access','private_alias_access',
           'private_constant_call_access','private_constant_access','public_rule_direct',
           'qualified_exported_sentence_rule','same_noun_and_rule_names_remain_module_local',
           'diamond_imports_share_defining_type_identity','diamond_same_spelling_keeps_nominal_types_distinct',
           'library_error_span_crlf','core_call_bypasses_local_binding','domain_appears_late'}
    selected=[c for c in all_package_cases() if c.name.startswith('constant_') or c.name in names]
    missing=names-{c.name for c in selected}
    if missing:raise ValueError('missing package smoke cases: '+str(sorted(missing)))
    return selected


def run(compiler,runtime,report):
    q=PackageQualification(compiler,runtime,report,profile=PROFILE,timeout=60,seed=SEED,
                           generated=0,malformed=0,native=True,reference=True)
    if not q.compiler.is_file() or not q.runtime.is_file():raise ValueError('build compiler and runtime before package smoke tests')
    with tempfile.TemporaryDirectory(prefix='rava package smoke ') as directory:
        q.root=Path(directory)
        process=q.invoke(['primitives','--json'])
        problem=q.process_problem(process)
        if not problem:
            try:validate_catalog_descriptors(json.loads(process.stdout)['primitives'])
            except (ValueError,KeyError,TypeError) as error:problem=str(error)
        q.record('canonical_primitive_descriptors',not problem,category='primitive_catalog',processes=[process],problem=problem,rules=('R003','R016','R027','R065'))
        for case in smoke_cases():q.package_case(case)
    return q.write_report()


def main(arguments=None):
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--workspace',type=Path,default=Path(__file__).resolve().parent.parent)
    p.add_argument('--compiler',type=Path);p.add_argument('--runtime',type=Path)
    p.add_argument('--report',type=Path,required=True)
    args=p.parse_args(arguments)
    if (args.compiler is None)!=(args.runtime is None):p.error('supply compiler and runtime together')
    try:
        compiler,runtime=(args.compiler,args.runtime) if args.compiler else cargo_artifacts(args.workspace)
        result=run(compiler,runtime,args.report)
    except (ValueError,OSError) as error:print(str(error),file=sys.stderr);return 2
    print('Rava package smoke:',result['counts'])
    return 0 if result['success'] else 1

if __name__=='__main__':sys.exit(main())
