"""Run the fixed M06-04 platform gate and retain task execution evidence."""
from __future__ import annotations
import argparse,json,os,re,subprocess,sys
from pathlib import Path
from datetime import datetime,timezone
from qualify_service_workflows import sha,save,checked,verify_source

STACK_CASE='native_stack_budget_becomes_an_indexed_interruption'
def expected_cases(root):
    names={}
    for filename,native in [('tasks.rs','native'),('task_services.rs','native-relocated')]:
        text=(root/'crates/rava-cli/tests'/filename).read_text()
        for name in re.findall(r'#\[test\]\s*fn\s+([A-Za-z0-9_]+)',text):
            if name in names:raise ValueError('duplicate task test identity')
            names[name]={native} if name==STACK_CASE else {native,'reference'}
    if not names or STACK_CASE not in names:raise ValueError('task source matrix absent')
    return names

def validate_tasks(rows,expected):
    seen=set();sources={}
    for row in rows:
        key=(row.get('case'),row.get('engine'))
        if key in seen or row.get('status')!='passed' or row.get('output')!='true\n':raise ValueError('duplicate or failed task execution')
        if key[0] not in expected or key[1] not in expected[key[0]]:raise ValueError('unexpected task execution')
        identity=row.get('source_sha256','')
        if not re.fullmatch('[0-9a-f]{64}',identity):raise ValueError('task source identity missing')
        if key[0] in sources and sources[key[0]]!=identity:raise ValueError('engines used different task source')
        sources[key[0]]=identity;seen.add(key)
    wanted={(name,engine) for name,engines in expected.items()for engine in engines}
    if seen!=wanted:raise ValueError('task execution matrix incomplete')
    return {'scenarios':len(expected),'executions':len(rows),'passed':len(rows),'failed':0,'skipped':0,'native_only_stack_scenarios':1}

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--workspace',type=Path,default=Path.cwd());ap.add_argument('--source-manifest',type=Path,required=True);ap.add_argument('--report-dir',type=Path,required=True);ap.add_argument('--timeout',type=int,default=2400);a=ap.parse_args()
    root=a.workspace.resolve();out=a.report_dir.resolve()
    if out.exists():raise SystemExit('choose an absent report directory')
    env={**os.environ,'RAVA_TASK_EVIDENCE':str(out/'task-cases.jsonl')}
    command=[sys.executable,'-B',str(root/'tools/qualify_service_workflows.py'),'--workspace',str(root),'--source-manifest',str(a.source_manifest.resolve()),'--report-dir',str(out),'--timeout',str(a.timeout)]
    result=subprocess.run(command,cwd=root,env=env)
    record=json.loads((out/'run.json').read_text())
    if result.returncode or record['status']!='passed':return result.returncode or 1
    try:
        source=json.loads(a.source_manifest.read_text());verify_source(root,source)
        rows=[json.loads(line) for line in (out/'task-cases.jsonl').read_text().splitlines()if line.strip()]
        record['task_counts']=validate_tasks(rows,expected_cases(root))
        save(out/'task-cases.json',{'source_commit':source['commit'],'counts':record['task_counts'],'results':rows})
        pair=out/'pair';demo=pair/'task-demo'
        checked([pair/'rava','build','--manifest',root/'examples/tasks/rava.toml','-o',demo],cwd=root,env={**env,'RAVA_RUNTIME_LIB':str(pair/'librava_runtime.a')})
        actual=checked([demo,'--manifest',root/'examples/tasks/rava.toml','--grant','using=workers'],cwd=pair,env={'PATH':'/usr/bin:/bin'})
        if actual!='true\n':raise ValueError('standalone task example failed')
        record['artifacts']['task-demo']={'path':str(demo.relative_to(out)),'sha256':sha(demo),'bytes':demo.stat().st_size}
        record['task_standalone']={'output':actual,'magic':demo.read_bytes()[:4].hex(),'sha256':sha(demo)}
        review=root/'tools/verification/tasks'
        record['task_review_counts']={}
        for name,script,count,extra in [('source','run_source.py',45,['--transfer-code','E_RESOURCE','--source-commit',source['commit']]),('regressions','run_regressions.py',3,[])]:
            with (out/('task-'+name+'-review.log')).open('wb')as log:
                process=subprocess.run([sys.executable,'-B',str(review/script),'--compiler',str(pair/'rava'),'--runtime',str(pair/'librava_runtime.a'),'--report',str(out/('task-'+name+'-review.json')),*extra],cwd=root,env=env,stdout=log,stderr=subprocess.STDOUT,timeout=600)
            reviewed=json.loads((out/('task-'+name+'-review.json')).read_text())
            if process.returncode or reviewed['status']!='passed' or reviewed['counts']!={'passed':count,'failed':0,'skipped':0}:raise ValueError('task '+name+' review failed')
            if reviewed['artifacts']!={'compiler':record['artifacts']['rava']['sha256'],'runtime':record['artifacts']['librava_runtime.a']['sha256']}:raise ValueError('task review artifact mismatch')
            record['task_review_counts'][name]=reviewed['counts']
        with (out/'task-review-harness.log').open('wb')as log:
            process=subprocess.run([sys.executable,'-B','-m','unittest','discover','-s',str(review),'-p','test_*.py'],cwd=root,env=env,stdout=log,stderr=subprocess.STDOUT,timeout=60)
        if process.returncode:raise ValueError('task review harness failed')
        record['task_qualification_finished_at']=datetime.now(timezone.utc).isoformat()
    except Exception as error:record.update(status='failed',error=str(error))
    record['records']={str(p.relative_to(out)):sha(p)for p in out.iterdir()if p.is_file()and p.name!='run.json'}
    save(out/'run.json',record)
    print(json.dumps({key:record[key]for key in ['status','source_commit','gate_counts','task_counts','error']if key in record},indent=2),flush=True)
    return 0 if record['status']=='passed'else 1
if __name__=='__main__':raise SystemExit(main())
