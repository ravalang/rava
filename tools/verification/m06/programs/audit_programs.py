"""Independently validate complete-program execution and exact file observations."""
from __future__ import annotations
import argparse,hashlib,json
from pathlib import Path

def finished(process):
    return process.get('returncode')==0 and process.get('output_utf8_valid')is True and not any(process.get(k)for k in ['timed_out','output_limited','launch_error'])

def audit(report,fixtures):
    wanted={r['name']:r for r in fixtures}
    if not wanted or len(wanted)!=len(fixtures):raise ValueError('unique nonempty case set required')
    if report.get('status')!='passed' or report.get('selected_cases')!=[r['name']for r in fixtures]:raise ValueError('incomplete or differently selected report')
    if report.get('counts')!={'cases':len(fixtures),'executions':2*len(fixtures),'passed':len(fixtures),'failed':0,'skipped':0}:raise ValueError('invalid reported counts')
    observed=set();output_files=0
    for row in report.get('results',[]):
        name=row.get('case')
        if name not in wanted or name in observed:raise ValueError('duplicate or unknown result')
        observed.add(name);fixture=wanted[name]
        if row.get('status')!='passed'or row.get('errors')or not row.get('build_inputs_preserved'):raise ValueError('failed or modified source')
        if row.get('source')!=fixture['source']or row.get('source_sha256')!=hashlib.sha256(fixture['source'].encode()).hexdigest():raise ValueError('source mismatch')
        if row.get('expected_outputs')!=fixture['outputs']or row.get('expected_inputs')!=fixture['inputs']:raise ValueError('file expectations changed')
        steps=row.get('steps',[])
        if len(steps)!=4 or not all(finished(p)for p in steps):raise ValueError('missing or incomplete execution stage')
        if 'check'not in steps[0]['command']or 'build'not in steps[1]['command']or 'reference'not in steps[2]['command']:raise ValueError('wrong execution stages')
        if '/relocated/'not in steps[3]['command'][0]or row.get('native_magic')not in ['cffaedfe','7f454c46']:raise ValueError('relocated native evidence absent')
        engines=row.get('engines',{})
        if set(engines)!={'native','reference'}:raise ValueError('both engines required')
        for index,engine in [(2,'reference'),(3,'native')]:
            actual=engines[engine];p=actual.get('process',{})
            if actual.get('status')!='passed'or not actual.get('inputs_preserved')or not finished(p):raise ValueError('failed engine')
            if p!=steps[index]or p.get('stdout')!=fixture['expected_stdout']or p.get('stderr'):raise ValueError('process observation mismatch')
            if actual.get('inputs')!=fixture['inputs']or actual.get('outputs')!=fixture['outputs']:raise ValueError('file content or file set mismatch')
        output_files+=len(fixture['outputs'])
    if observed!=set(wanted):raise ValueError('missing case result')
    return {'status':'passed','programs':len(fixtures),'native_executions':len(fixtures),'reference_executions':len(fixtures),'output_files_per_engine':output_files,'failed':0,'skipped':0}

def main():
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--report',type=Path,required=True);parser.add_argument('--cases',type=Path,required=True);parser.add_argument('--output',type=Path,required=True);a=parser.parse_args()
    if a.output.exists():raise ValueError('audit output already exists')
    result=audit(json.loads(a.report.read_text()),json.loads(a.cases.read_text()));result['report_sha256']=hashlib.sha256(a.report.read_bytes()).hexdigest();result['cases_sha256']=hashlib.sha256(a.cases.read_bytes()).hexdigest()
    a.output.write_text(json.dumps(result,indent=2)+'\n');print(result)
if __name__=='__main__':main()
