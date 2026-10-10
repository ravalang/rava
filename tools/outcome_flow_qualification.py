#!/usr/bin/env python3
"""Native/reference regression tests for guarded outcome consumption and pipeline exits."""
from pathlib import Path
import argparse
import json
import tempfile
from functional_acceptance import FunctionalQualification
from functional_oracle import output as oracle_output
from native_qualification import source_case, SEED

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / 'crates/rava-compiler/tests/fixtures/outcome-flow/manifest.json'

def cases():
    return [source_case('flow_'+r['name'],(ROOT/r['path']).read_text(),profile='m02-functional-complete',output=r['output'],diagnostic=r['diagnostic'],rules=('R021','R023','R027','R029','R030')) for r in json.loads(MANIFEST.read_text())]

def run(compiler, runtime, report):
    q=FunctionalQualification(compiler,runtime,report,profile='m02-functional-complete',reference=True,generated=0,malformed=0,timeout=90,seed=SEED)
    with tempfile.TemporaryDirectory(prefix='rava outcome flow ') as directory:
        q.root=Path(directory)
        for case in cases():
            if case.output is not None:
                observed=oracle_output(case.source.decode())
                if observed!=case.output:raise ValueError((case.name,observed,case.output))
            q.source_test(case)
            q.reference_test(case)
    return q.write_report()

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--compiler',type=Path,required=True)
    parser.add_argument('--runtime',type=Path,required=True)
    parser.add_argument('--report',type=Path,required=True)
    args=parser.parse_args()
    result=run(args.compiler,args.runtime,args.report)
    print(result['counts'])
    raise SystemExit(0 if result['success'] else 1)
