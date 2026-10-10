"""Run the repository gate and retain complete service-workflow evidence."""
from __future__ import annotations
import argparse,hashlib,json,os,platform,re,shutil,signal,subprocess,time
from pathlib import Path
from datetime import datetime,timezone

def sha(path):
    h=hashlib.sha256()
    with Path(path).open('rb') as f:
        for block in iter(lambda:f.read(1048576),b''):h.update(block)
    return h.hexdigest()
def save(path,data):
    path=Path(path);temporary=path.with_suffix(path.suffix+'.tmp');temporary.write_text(json.dumps(data,indent=2,ensure_ascii=False)+'\n');temporary.replace(path)
def verify_source(root,manifest):
    failures=[name for name,h in manifest['files'].items() if not (root/name).is_file() or sha(root/name)!=h]
    if failures:raise ValueError('source mismatch: '+', '.join(failures[:8]))
    return len(manifest['files'])
def gate_counts(text, smoke_counts=None):
    if 'Rust, Python, specification, and native source verification completed.' not in text or 'test result: FAILED' in text:
        raise ValueError('repository gate did not finish successfully')
    tests = sum(int(n) for n in re.findall(r'test result: ok\. (\d+) passed', text))
    docs = sum(int(n) for n in re.findall(r'Doc-tests[^\n]*\n[\s\S]*?test result: ok\. (\d+) passed', text))
    python = [int(n) for n in re.findall(r'Ran (\d+) tests?', text)]
    if tests < docs or not python:
        raise ValueError('missing test counts')
    if smoke_counts is None:
        # Preserve historical drivers; current callers supply checked report counts.
        for marker in ["'passed': 191, 'failed': 0, 'skipped': 0", "'passed': 37, 'failed': 0, 'skipped': 0", '\"passed\": 54']:
            if marker not in text:
                raise ValueError('missing smoke result: ' + marker)
        smoke_counts = {'native_reference_smoke': 191, 'package_smoke': 37, 'M05_resource_smoke': 54}
    if (set(smoke_counts) != {'native_reference_smoke', 'package_smoke', 'M05_resource_smoke'}
            or any(type(n) is not int or n <= 0 for n in smoke_counts.values())):
        raise ValueError('invalid measured smoke counts')
    return {'rust': tests - docs, 'documentation': docs, 'python': sum(python), **smoke_counts}

def workflow_counts(rows,expected_cases=33):
    seen=set()
    for row in rows:
        key=(row['case'],row['engine'])
        if row.get('status')!='passed' or row['engine'] not in ('native','reference') or key in seen:raise ValueError('incomplete or duplicate workflow record')
        seen.add(key)
    names={name for name,_ in seen}
    if len(names)!=expected_cases or seen!={(name,engine) for name in names for engine in ('native','reference')}:raise ValueError('workflow matrix is incomplete')
    return {'scenarios':len(names),'executions':len(rows),'passed':len(rows),'failed':0,'skipped':0}
def checked(command,**kw):
    r=subprocess.run([str(x)for x in command],capture_output=True,text=True,timeout=30,**kw)
    if r.returncode:raise RuntimeError('command failed: '+str(command)+'\n'+r.stderr[-3000:])
    return r.stdout

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--workspace',type=Path,default=Path.cwd());ap.add_argument('--source-manifest',type=Path,required=True);ap.add_argument('--report-dir',type=Path,required=True);ap.add_argument('--timeout',type=int,default=2400);a=ap.parse_args()
    root=a.workspace.resolve();out=a.report_dir.resolve()
    if out.exists():raise SystemExit('report directory already exists; use a new run directory')
    out.mkdir(parents=True);source=json.loads(a.source_manifest.read_text());verify_source(root,source)
    env={**os.environ,'CARGO_NET_OFFLINE':'true','CARGO_BUILD_JOBS':'1','CARGO_INCREMENTAL':'0','CARGO_PROFILE_DEV_DEBUG':'0','CARGO_PROFILE_TEST_DEBUG':'0','RUST_TEST_THREADS':'1','CARGO_TARGET_DIR':str(root/'target'),'RAVA_WORKFLOW_EVIDENCE':str(out/'workflow-cases.jsonl'),'PYTHONDONTWRITEBYTECODE':'1'}
    temp=root/'target/qualification/service-temporary';temp.mkdir(parents=True,exist_ok=True);env['TMPDIR']=str(temp)
    record={'status':'running','source_commit':source['commit'],'source_manifest_sha256':sha(a.source_manifest),'started_at':datetime.now(timezone.utc).isoformat(),'platform':platform.platform(),'machine':platform.machine(),'command':['cargo','xtask','verify'],'environment':{k:env[k] for k in ['CARGO_NET_OFFLINE','CARGO_BUILD_JOBS','CARGO_INCREMENTAL','CARGO_PROFILE_DEV_DEBUG','CARGO_PROFILE_TEST_DEBUG','RUST_TEST_THREADS','CARGO_TARGET_DIR','TMPDIR','RAVA_CLANG'] if k in env},'toolchain':checked(['rustc','-Vv'],cwd=root,env=env),'cargo':checked(['cargo','-V'],cwd=root,env=env),'clang':checked([env.get('RAVA_CLANG','clang'),'--version'],cwd=root,env=env),'python':platform.python_version()}
    save(out/'run.json',record);code=1
    try:
        with (out/'verify.log').open('wb')as log:
            process=subprocess.Popen(record['command'],cwd=root,env=env,stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
            try:code=process.wait(timeout=a.timeout)
            except (subprocess.TimeoutExpired,KeyboardInterrupt):
                os.killpg(process.pid,signal.SIGTERM)
                try:process.wait(timeout=10)
                except subprocess.TimeoutExpired:os.killpg(process.pid,signal.SIGKILL);process.wait()
                raise RuntimeError('qualification interrupted or exceeded its configured timeout')
        record['exit_code']=code
        if code:raise RuntimeError('repository gate failed; inspect verify.log')
        record['gate_counts']=gate_counts((out/'verify.log').read_text())
        rows=[json.loads(s) for s in (out/'workflow-cases.jsonl').read_text().splitlines() if s.strip()]
        record['workflow_counts']=workflow_counts(rows);save(out/'workflow-cases.json',{'source_commit':source['commit'],'counts':record['workflow_counts'],'results':rows})
        record['source_files_checked']=verify_source(root,source)
        pair=out/'pair';pair.mkdir();record['artifacts']={}
        for name in ['rava','librava_runtime.a']:
            original=root/'target/debug'/name;target=pair/name;shutil.copy2(original,target)
            if sha(original)!=sha(target):raise ValueError('artifact changed during copy')
            record['artifacts'][name]={'path':str(target.relative_to(out)),'sha256':sha(target),'bytes':target.stat().st_size}
        review=root/'tools/verification/service_workflows'
        with (out/'source-review.log').open('wb')as log:
            result=subprocess.run(['python3','-B',str(review/'review.py'),'--compiler',str(pair/'rava'),'--runtime',str(pair/'librava_runtime.a'),'--source-commit',source['commit'],'--clang',env.get('RAVA_CLANG','clang'),'--report',str(out/'source-review.json')],cwd=root,env=env,stdout=log,stderr=subprocess.STDOUT,timeout=300)
        if result.returncode:raise ValueError('fixed source review failed')
        reviewed=json.loads((out/'source-review.json').read_text())
        if reviewed['status']!='passed' or reviewed['counts']['passed']!=108 or reviewed['counts']['failed'] or reviewed['counts']['skipped']:raise ValueError('source review matrix incomplete')
        if reviewed['hashes']['compiler']!=record['artifacts']['rava']['sha256'] or reviewed['hashes']['runtime']!=record['artifacts']['librava_runtime.a']['sha256']:raise ValueError('source review artifact mismatch')
        record['source_review_counts']=reviewed['counts']
        with (out/'source-review-harness.log').open('wb')as log:
            result=subprocess.run(['python3','-B','-m','unittest','discover','-s',str(review),'-p','test_*.py'],cwd=root,env=env,stdout=log,stderr=subprocess.STDOUT,timeout=30)
        if result.returncode:raise ValueError('source-review harness failed')
        # Build and execute an ordinary standalone executable through the released CLI.
        demo=pair/'package-demo';checked([pair/'rava','build','--manifest',root/'examples/modules/rava.toml','-o',demo],cwd=root,env={**env,'RAVA_RUNTIME_LIB':str(pair/'librava_runtime.a')})
        actual=checked([demo],cwd=pair,env={'PATH':'/usr/bin:/bin'})
        if actual!='42\n':raise ValueError('standalone package example differs from 42')
        record['standalone']={'output':actual,'sha256':sha(demo),'magic':demo.read_bytes()[:4].hex(),'description':checked(['file',demo]).strip()}
        record['artifacts']['package-demo']={'path':str(demo.relative_to(out)),'sha256':sha(demo),'bytes':demo.stat().st_size}
        for name in ['native-smoke.json','package-smoke.json','m05-smoke.json']:
            shutil.copy2(root/'target/qualification'/name,out/name)
        record.update(status='passed',exit_code=0)
    except Exception as e:record.update(status='failed',error=str(e));code=1
    finally:
        record['finished_at']=datetime.now(timezone.utc).isoformat()
        record['records']={str(p.relative_to(out)):sha(p) for p in out.glob('*') if p.is_file() and p.name!='run.json'}
        save(out/'run.json',record)
    print(json.dumps({k:record[k] for k in ['status','source_commit','gate_counts','workflow_counts','error'] if k in record},indent=2),flush=True)
    return 0 if record['status']=='passed' else code or 1
if __name__=='__main__':raise SystemExit(main())
