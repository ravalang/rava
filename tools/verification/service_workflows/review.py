"""Run fixed workflow composition checks against explicit, immutable platform artifacts."""
from pathlib import Path
from datetime import datetime,timezone
import argparse,hashlib,json,os,subprocess,tempfile,platform
Q=Path(__file__).resolve().parent

def sha(path):
    h=hashlib.sha256()
    with Path(path).open('rb') as f:
        for b in iter(lambda:f.read(1048576),b''):h.update(b)
    return h.hexdigest()

def valid_labels(data,doc):
    for diagnostic in doc.get('diagnostics',[]):
        for label in diagnostic.get('labels',[]):
            start,end=label['start'],label['end']
            if not 0<=start<=end<=len(data):return False
            try:prefix=data[:start].decode('utf-8');data[start:end].decode('utf-8')
            except UnicodeDecodeError:return False
            prefix=prefix.replace('\r\n','\n').replace('\r','\n');last=prefix.rsplit('\n',1)[-1]
            if label.get('line')!=prefix.count('\n')+1:return False
            if label.get('column')!=len(last)+1:return False
            if label.get('utf16_column')!=len(last.encode('utf-16-le'))//2+1:return False
    return True

def execute(command,cwd,env,timeout):
    try:
        p=subprocess.run([str(c) for c in command],cwd=cwd,env=env,capture_output=True,text=True,timeout=timeout)
        return {'command':[str(c) for c in command],'exit_code':p.returncode,'stdout':p.stdout,'stderr':p.stderr,'timeout':False}
    except subprocess.TimeoutExpired as e:
        def text(x):return x.decode(errors='replace') if isinstance(x,bytes) else x or ''
        return {'command':[str(c) for c in command],'exit_code':None,'stdout':text(e.stdout),'stderr':text(e.stderr),'timeout':True}

def main(argv=None):
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument('--compiler',type=Path,required=True);ap.add_argument('--runtime',type=Path);ap.add_argument('--cases',type=Path,default=Q/'cases.json');ap.add_argument('--report',type=Path,required=True);ap.add_argument('--source-commit',required=True);ap.add_argument('--clang');ap.add_argument('--timeout',type=float,default=30);a=ap.parse_args(argv)
    assert not a.report.exists(),'Result destination already exists'
    compiler=a.compiler.resolve();runtime=a.runtime.resolve() if a.runtime else None;case_path=a.cases.resolve();cases=json.loads(case_path.read_text())['cases'];assert len(cases)==len({r['name'] for r in cases})==32
    hashes={'compiler':sha(compiler),'cases':sha(case_path),'runner':sha(__file__)}
    if runtime:hashes['runtime']=sha(runtime)
    record={'status':'running','source_commit':a.source_commit,'scope':'32 fixed composition/retention source programs; static checks across LF/CRLF/CR and pure reference/native execution','platform':{'system':platform.system(),'machine':platform.machine(),'python':platform.python_version()},'started_at':datetime.now(timezone.utc).isoformat(),'artifacts':{'compiler':str(compiler),'runtime':str(runtime) if runtime else None},'hashes':hashes,'results':[]}
    a.report.parent.mkdir(parents=True,exist_ok=True)
    def save():
        tmp=a.report.with_suffix('.tmp');tmp.write_text(json.dumps(record,indent=2,ensure_ascii=False)+'\n');tmp.replace(a.report)
    save()
    env={k:os.environ[k] for k in ['PATH','HOME','LANG','LC_ALL','TMPDIR'] if k in os.environ}
    if runtime:env['RAVA_RUNTIME_LIB']=str(runtime)
    if a.clang:env['RAVA_CLANG']=a.clang
    elif 'RAVA_CLANG' in os.environ:env['RAVA_CLANG']=os.environ['RAVA_CLANG']
    with tempfile.TemporaryDirectory(prefix='rava-workflow-source-review-') as root:
        tmp=Path(root)
        for row in cases:
            for form,newline in [('LF','\n'),('CRLF','\r\n'),('CR','\r')]:
                raw=row['source'].replace('\n',newline).encode();file=tmp/(row['name']+'-'+form+'.rava');file.write_bytes(raw)
                result=execute([compiler,'check',file,'--json'],tmp,env,a.timeout);error='';doc={}
                try:
                    assert not result['timeout'],'check timed out'
                    doc=json.loads(result['stdout'] if result['exit_code']==0 else result['stderr'])
                    expected=row['diagnostic'];codes=[d['code'] for d in doc.get('diagnostics',[])]
                    assert not {'E_LEX','E_PARSE'}&set(codes),('fixture syntax',codes)
                    assert result['exit_code']==(0 if expected is None else 1),(result['exit_code'],codes)
                    assert doc.get('success') is (expected is None),(expected,codes)
                    assert expected is None or expected in codes,(expected,codes)
                    assert valid_labels(raw,doc),'original-byte diagnostic coordinates'
                    assert file.read_bytes()==raw,'source mutation'
                except (ValueError,KeyError,AssertionError,TypeError) as e:error=str(e) or repr(e)
                record['results'].append({'name':row['name'],'mode':'check','line_endings':form,'status':'failed' if error else 'passed','error':error,'expected_diagnostic':row['diagnostic'],'diagnostics':doc.get('diagnostics',[]),'process':result})
                if error:print('FAIL',row['name'],form,error,flush=True)
            if row['execute']:
                file=tmp/(row['name']+'-LF.rava');raw=file.read_bytes()
                result=execute([compiler,'reference',file],tmp,env,a.timeout)
                good=result['exit_code']==0 and result['stdout']==row['stdout'] and not result['stderr'] and file.read_bytes()==raw
                record['results'].append({'name':row['name'],'mode':'reference','status':'passed' if good else 'failed','error':'' if good else 'pure reference output mismatch','process':result})
                if not good:print('FAIL',row['name'],'reference',result,flush=True)
                if runtime:
                    executable=tmp/(row['name']+'-build');build=execute([compiler,'build',file,'-o',executable],tmp,env,a.timeout);actual=None;good=build['exit_code']==0 and executable.is_file()
                    if good:
                        relocated=tmp/(row['name']+'-relocated');relocated.mkdir();destination=relocated/'program';executable.rename(destination);actual=execute([destination],relocated,{'PATH':env.get('PATH','/usr/bin:/bin'),'LANG':'C'},a.timeout);good=actual['exit_code']==0 and actual['stdout']==row['stdout'] and not actual['stderr'];destination.unlink()
                    record['results'].append({'name':row['name'],'mode':'native-relocated','status':'passed' if good else 'failed','error':'' if good else 'pure native output/build mismatch','build':build,'process':actual})
                    if not good:print('FAIL',row['name'],'native',build,actual,flush=True)
            save()
    assert sha(compiler)==hashes['compiler'];assert sha(case_path)==hashes['cases'];assert sha(__file__)==hashes['runner']
    if runtime:assert sha(runtime)==hashes['runtime']
    failed=sum(r['status']=='failed' for r in record['results']);record.update(status='failed' if failed else 'passed',finished_at=datetime.now(timezone.utc).isoformat(),counts={'source_cases':len(cases),'check':96,'reference':6,'native':6 if runtime else 0,'passed':len(record['results'])-failed,'failed':failed,'skipped':0});save();print(record['counts']);return int(bool(failed))
if __name__=='__main__':raise SystemExit(main())
