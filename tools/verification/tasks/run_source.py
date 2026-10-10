"""Frozen-pair task source review with exact diagnostics and relocated native execution."""
from __future__ import annotations
import argparse,hashlib,json,os,shutil,sys,tempfile
from dataclasses import asdict
from datetime import datetime,timezone
from pathlib import Path
ROOT=next(p for p in Path(__file__).resolve().parents if (p/'tools/native_qualification.py').is_file())
sys.path.insert(0,str(ROOT/'tools'))
from native_qualification import run_command

def sha(path):
    h=hashlib.sha256()
    with Path(path).open('rb') as f:
        for block in iter(lambda:f.read(1048576),b''):h.update(block)
    return h.hexdigest()
def manifest(row):
    text='''[project]
name="task-source-review"
language="0.0.1"
unicode="16.0.0"
markdown="commonmark-0.31.2-safe"
[grants.workers]
kind="task"
maximum_tasks='''+str(row['maximum'])+'\n'
    if row['state']:text+='[grants.state]\nkind="state"\nmaximum_cells=64\n'
    text+='[modules]\nTaskSource="main.rava"\n'
    return text

def expected_diagnostic(p,code):
    if not p.completed or p.returncode==0:return False,[]
    try:data=json.loads(p.stderr or p.stdout)
    except (ValueError,TypeError):return False,[]
    rows=data.get('diagnostics',[])
    return bool(rows) and any(row.get('code')==code for row in rows),rows

def main(argv=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--compiler',type=Path,required=True);parser.add_argument('--runtime',type=Path,required=True)
    parser.add_argument('--cases',type=Path,default=Path(__file__).with_name('source-cases.json'));parser.add_argument('--report',type=Path,required=True)
    parser.add_argument('--source-commit');parser.add_argument('--transfer-code',required=True);parser.add_argument('--only',action='append',default=[])
    args=parser.parse_args(argv);compiler=args.compiler.resolve();runtime=args.runtime.resolve();rows=json.loads(args.cases.read_text())
    if args.only:rows=[row for row in rows if row['name'] in args.only]
    if not rows:raise ValueError('No source cases selected')
    if args.report.exists():raise ValueError('Report exists; preserve previous run')
    env={k:v for k,v in os.environ.items() if not k.startswith('RAVA_') or k=='RAVA_CLANG'};env['RAVA_RUNTIME_LIB']=str(runtime)
    identities={'compiler':sha(compiler),'runtime':sha(runtime)}
    report={'status':'running','source_commit_at_run':args.source_commit,'started_at':datetime.now(timezone.utc).isoformat(),'scope':'45 fixed independent task transfer/order/nesting/report source cases','artifacts':identities,'cases_sha256':sha(args.cases),'runner_sha256':sha(__file__),'transfer_diagnostic':args.transfer_code,'results':[]}
    args.report.parent.mkdir(parents=True,exist_ok=True)
    def save():
        temp=args.report.with_suffix('.tmp');temp.write_text(json.dumps(report,ensure_ascii=False,indent=2)+'\n');temp.replace(args.report)
    save()
    for row in rows:
        result={'case':row['name'],'source':row['source'],'status':'running','steps':[]}
        with tempfile.TemporaryDirectory(prefix='rava-tasks-independent-') as folder:
            base=Path(folder);source=base/'main.rava';source.write_text('domain TaskSource\n\n'+row['source']);config=base/'rava.toml';config.write_text(manifest(row));exe=base/'program'
            source_hash=sha(source);manifest_hash=sha(config)
            def run(command,cwd=base,environment=env):
                p=run_command(command,cwd=cwd,environment=environment,timeout=60);result['steps'].append(asdict(p));return p
            p=run([compiler,'check','--manifest',config,'--json'])
            error=''
            if row['diagnostic']:
                code=args.transfer_code if row['diagnostic']=='TRANSFER' else row['diagnostic'];good,diagnostics=expected_diagnostic(p,code);result.update(expected_diagnostic=code,diagnostics=diagnostics)
                if not good:error='expected diagnostic '+code
            elif not p.completed or p.returncode:error='positive source rejected'
            else:
                p=run([compiler,'build','--manifest',config,'--entry','TaskSource.main','-o',exe])
                if not p.completed or p.returncode:error='native build failed'
                else:
                    with exe.open('rb') as f:magic=f.read(4).hex()
                    if magic not in ['cffaedfe','7f454c46']:error='unrecognized native executable'
                    else:
                        grant=['--grant','using=workers']+(['--grant','state=state'] if row['state'] else [])
                        p=run([compiler,'reference','--manifest',config,'--entry','TaskSource.main',*grant])
                        if not p.completed or p.returncode or p.stdout!=row['output'] or p.stderr:error='reference result differs'
                        moved=base/'relocated';moved.mkdir();exe.rename(moved/'program');binary=moved/'program'
                        clean={k:v for k,v in env.items() if k!='RAVA_RUNTIME_LIB'};clean['PATH']='/usr/bin:/bin'
                        p=run([binary,'--manifest',config,*grant],moved,clean)
                        if not p.completed or p.returncode or p.stdout!=row['output'] or p.stderr:error=(error+'; ' if error else '')+'native result differs'
                        result.update(expected=row['output'],native_magic=magic)
            preserved=sha(source)==source_hash and sha(config)==manifest_hash
            if not preserved:error='source or manifest changed during execution'
            result.update(status='failed' if error else 'passed',error=error,inputs_preserved=preserved)
            report['results'].append(result);save();print(result['status'].upper(),row['name'],error,flush=True)
    if identities!={'compiler':sha(compiler),'runtime':sha(runtime)}:raise ValueError('Frozen artifacts changed')
    failures=sum(row['status']=='failed' for row in report['results']);report.update(status='failed' if failures else 'passed',counts={'passed':len(rows)-failures,'failed':failures,'skipped':0},finished_at=datetime.now(timezone.utc).isoformat());save();print(report['counts']);return int(bool(failures))
if __name__=='__main__':raise SystemExit(main())
