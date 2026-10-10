"""Run complete M06 programs on frozen native/reference artifacts with file oracles."""
from __future__ import annotations
import argparse,hashlib,json,os,platform,shutil,sys,tempfile
from dataclasses import asdict
from datetime import datetime,timezone
from pathlib import Path
ROOT=next(p for p in Path(__file__).resolve().parents if (p/'tools/native_qualification.py').is_file())
sys.path.insert(0,str(ROOT/'tools'))
from native_qualification import run_command

def sha(path):
    h=hashlib.sha256()
    with Path(path).open('rb')as f:
        for chunk in iter(lambda:f.read(1048576),b''):h.update(chunk)
    return h.hexdigest()
def manifest(row):
    return '''[project]
name="integrated-review"
language="0.0.1"
unicode="16.0.0"
markdown="commonmark-0.31.2-safe"
[grants.workers]
kind="task"
maximum_tasks=MAXIMUM
[grants.reader]
kind="file-read"
root="input"
maximum_bytes=1048576
[grants.writer]
kind="file-write"
root="output"
maximum_bytes=1048576
persistence="durable"
[modules]
Integrated="main.rava"
'''.replace('MAXIMUM',str(row['maximum']))
def normal_path(name):
    p=Path(name)
    if not name or p.is_absolute() or any(v in ['..','.']for v in p.parts) or len(p.parts)!=1:raise ValueError('fixture requires one relative filename')
    return p

def validate_cases(rows):
    if not isinstance(rows,list)or not rows:raise ValueError('nonempty case list required')
    seen=set()
    for row in rows:
        if not isinstance(row.get('name'),str)or row['name']in seen:raise ValueError('duplicate or absent case name')
        seen.add(row['name'])
        if not isinstance(row.get('source'),str)or not row['source'].startswith('domain Integrated\n'):raise ValueError('source domain missing')
        if row.get('expected_stdout')!='true\n':raise ValueError('case oracle missing')
        if not isinstance(row.get('maximum'),int)or row['maximum']<=0:raise ValueError('positive task grant required')
        for group in ['inputs','outputs','existing_outputs']:
            for name,value in row[group].items():normal_path(name);bytes.fromhex(value)
    return seen

def fixture(base,row):
    base.mkdir()
    (base/'main.rava').write_text(row['source'],encoding='utf-8')
    (base/'rava.toml').write_text(manifest(row),encoding='utf-8')
    for name,values in [('input',row['inputs']),('output',row['existing_outputs'])]:
        (base/name).mkdir()
        for path,encoded in values.items():(base/name/normal_path(path)).write_bytes(bytes.fromhex(encoded))

def tree(base):
    result={}
    for p in sorted(base.rglob('*')):
        if p.is_symlink():raise ValueError('unexpected fixture symlink')
        if p.is_file():result[str(p.relative_to(base))]=p.read_bytes().hex()
    return result

def exact_process(p,expected):
    return p.completed and p.returncode==0 and not p.stderr and p.stdout==expected

def main(argv=None):
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--compiler',type=Path,required=True);ap.add_argument('--runtime',type=Path,required=True)
    ap.add_argument('--source-commit',required=True);ap.add_argument('--cases',type=Path,default=Path(__file__).with_name('cases.json'))
    ap.add_argument('--report',type=Path,required=True);ap.add_argument('--clang',default=os.environ.get('RAVA_CLANG'));ap.add_argument('--only',action='append',default=[])
    a=ap.parse_args(argv);rows=json.loads(a.cases.read_text());names=validate_cases(rows)
    if a.only:
        if len(set(a.only))!=len(a.only)or not set(a.only)<=names:raise ValueError('unknown or duplicate case selection')
        rows=[r for r in rows if r['name']in a.only]
    if a.report.exists():raise ValueError('report exists; retain earlier run')
    compiler=a.compiler.resolve();runtime=a.runtime.resolve();identity={'compiler':sha(compiler),'runtime':sha(runtime)}
    env={k:v for k,v in os.environ.items()if not k.startswith('RAVA_')};env['RAVA_RUNTIME_LIB']=str(runtime)
    if a.clang:env['RAVA_CLANG']=a.clang
    report={'status':'running','scope':'Complete structured-document/audio task and persistence workflows','source_commit':a.source_commit,'platform':platform.platform(),'started_at':datetime.now(timezone.utc).isoformat(),'artifacts':identity,'runner_sha256':sha(__file__),'cases_sha256':sha(a.cases),'selected_cases':[r['name']for r in rows],'results':[]}
    a.report.parent.mkdir(parents=True,exist_ok=True)
    def save():
        temp=a.report.with_suffix('.tmp');temp.write_text(json.dumps(report,indent=2,ensure_ascii=False)+'\n');temp.replace(a.report)
    save()
    for row in rows:
        result={'case':row['name'],'status':'running','source_sha256':hashlib.sha256(row['source'].encode()).hexdigest(),'source':row['source'],'manifest':manifest(row),'expected_stdout':row['expected_stdout'],'expected_outputs':row['outputs'],'expected_inputs':row['inputs'],'steps':[],'engines':{}}
        errors=[]
        with tempfile.TemporaryDirectory(prefix='rava-integrated-program-')as directory:
            root=Path(directory);build=root/'build';fixture(build,row);config=build/'rava.toml';binary=build/'program'
            def call(command,cwd,environment):
                p=run_command(command,cwd=cwd,environment=environment,timeout=90);result['steps'].append(asdict(p));return p
            p=call([compiler,'check','--manifest',config,'--json'],build,env)
            if not p.completed or p.returncode or p.stderr:errors.append('positive source rejected')
            if not errors:
                p=call([compiler,'build','--manifest',config,'--entry','Integrated.main','-o',binary],build,env)
                if not p.completed or p.returncode or not binary.is_file():errors.append('native build failed')
            if not errors:
                with binary.open('rb')as f:magic=f.read(4).hex()
                result['native_magic']=magic
                if magic not in ['cffaedfe','7f454c46']:errors.append('native executable format missing')
            if not errors:
                moved=root/'relocated';moved.mkdir();binary.rename(moved/'program');binary=moved/'program'
                grants=['--grant','using=workers','--grant','input=reader','--grant','output=writer']
                for engine in ['reference','native']:
                    base=root/engine;fixture(base,row);source_hash=sha(base/'main.rava');manifest_hash=sha(base/'rava.toml')
                    command=[compiler,'reference','--manifest',base/'rava.toml','--entry','Integrated.main',*grants]if engine=='reference'else[binary,'--manifest',base/'rava.toml',*grants]
                    environment=env if engine=='reference'else{'PATH':'/usr/bin:/bin'}
                    p=call(command,base if engine=='reference'else moved,environment)
                    inputs=tree(base/'input');outputs=tree(base/'output')
                    unchanged=inputs==row['inputs'] and sha(base/'main.rava')==source_hash and sha(base/'rava.toml')==manifest_hash
                    ok=exact_process(p,row['expected_stdout'])and outputs==row['outputs']and unchanged
                    result['engines'][engine]={'status':'passed'if ok else'failed','process':asdict(p),'inputs_preserved':unchanged,'inputs':inputs,'outputs':outputs}
                    if not ok:errors.append(engine+' process, output or file oracle mismatch')
            preserved=(build/'main.rava').read_text()==row['source'] and (build/'rava.toml').read_text()==manifest(row)
            if not preserved:errors.append('build source changed')
            result.update(status='failed'if errors else'passed',errors=errors,build_inputs_preserved=preserved)
        report['results'].append(result);save();print(result['status'].upper(),row['name'],'; '.join(errors),flush=True)
    if identity!={'compiler':sha(compiler),'runtime':sha(runtime)}:raise ValueError('frozen artifacts changed')
    failed=sum(r['status']=='failed'for r in report['results']);execution_count=sum(len(r['engines'])for r in report['results'])
    report.update(status='failed'if failed else'passed',counts={'cases':len(rows),'executions':execution_count,'passed':len(rows)-failed,'failed':failed,'skipped':0},finished_at=datetime.now(timezone.utc).isoformat());save();print(report['counts']);return int(bool(failed))
if __name__=='__main__':raise SystemExit(main())
