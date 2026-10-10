"""Targeted task ownership and failed-worker cleanup regressions."""
from __future__ import annotations
import argparse,json,os,shutil,tempfile
from pathlib import Path
from datetime import datetime,timezone
from dataclasses import asdict
from run_source import sha,manifest,run_command,expected_diagnostic

def main(argv=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--compiler',type=Path,required=True);parser.add_argument('--runtime',type=Path,required=True);parser.add_argument('--report',type=Path,required=True)
    a=parser.parse_args(argv);root=Path(__file__).resolve().parent;compiler=a.compiler.resolve();runtime=a.runtime.resolve()
    if a.report.exists():raise ValueError('Preserve earlier result; choose a new output path')
    identity={'compiler':sha(compiler),'runtime':sha(runtime)};environment={k:v for k,v in os.environ.items() if not k.startswith('RAVA_') or k=='RAVA_CLANG'};environment['RAVA_RUNTIME_LIB']=str(runtime)
    result={'status':'running','started_at':datetime.now(timezone.utc).isoformat(),'artifacts':identity,'runner_sha256':sha(__file__),'results':[]}
    a.report.parent.mkdir(parents=True,exist_ok=True)
    def save():
        p=a.report.with_suffix('.tmp');p.write_text(json.dumps(result,indent=2)+'\n');p.replace(a.report)
    save()
    for filename,domain,negative in [('loop-transfer-regression.rava','LoopTransferReview',True),('cell-write-transfer-regression.rava','CellWriteTransferReview',True),('fault-cleanup.rava','FaultCleanupReview',False)]:
        row={'case':filename,'source_sha256':sha(root/filename),'expected':'E_RESOURCE' if negative else 'true\n','steps':[],'status':'running'}
        env=environment.copy()
        if not negative:env['RAVA_MAX_BITS']='32'
        with tempfile.TemporaryDirectory(prefix='rava-task-regression-') as folder:
            base=Path(folder);source=base/'main.rava';shutil.copyfile(root/filename,source);config=base/'rava.toml';config.write_text(manifest({'maximum':1,'state':True}).replace('TaskSource="main.rava"',domain+'="main.rava"').replace('maximum_cells=64','maximum_cells=2'));source_hash=sha(source);config_hash=sha(config)
            def run(command,cwd=base,env=env):
                process=run_command(command,cwd=cwd,environment=env,timeout=45);row['steps'].append(asdict(process));return process
            p=run([compiler,'check','--manifest',config,'--json']);good=False
            if negative:good,_=expected_diagnostic(p,'E_RESOURCE')
            elif p.completed and p.returncode==0:
                binary=base/'program';p=run([compiler,'build','--manifest',config,'--entry',domain+'.main','-o',binary])
                if p.completed and p.returncode==0:
                    location=base/'relocated';location.mkdir();binary.rename(location/'program');binary=location/'program';grants=['--grant','using=workers','--grant','state=state'];ref=run([compiler,'reference','--manifest',config,'--entry',domain+'.main',*grants]);native_env={k:v for k,v in env.items() if k!='RAVA_RUNTIME_LIB'};native_env['PATH']='/usr/bin:/bin';native=run([binary,'--manifest',config,*grants],location,native_env)
                    good=all(p.completed and p.returncode==0 and p.stdout=='true\n' and not p.stderr for p in [ref,native])
            if source_hash!=sha(source) or config_hash!=sha(config):good=False
            row['status']='passed' if good else 'failed';result['results'].append(row);save();print(row['status'],filename,flush=True)
    if identity!={'compiler':sha(compiler),'runtime':sha(runtime)}:raise ValueError('Frozen artifacts changed')
    failed=sum(r['status']=='failed' for r in result['results']);result.update(status='failed' if failed else 'passed',counts={'passed':3-failed,'failed':failed,'skipped':0},finished_at=datetime.now(timezone.utc).isoformat());save();return int(bool(failed))
if __name__=='__main__':raise SystemExit(main())
