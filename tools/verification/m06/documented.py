from pathlib import Path
from datetime import datetime,timezone
from dataclasses import asdict
import json,re,sys,os,hashlib,argparse,tempfile,shutil
ap=argparse.ArgumentParser();ap.add_argument('--workspace',type=Path,required=True);ap.add_argument('--compiler',type=Path,required=True);ap.add_argument('--runtime',type=Path,required=True);ap.add_argument('--report',type=Path,required=True)
args=ap.parse_args();root=args.workspace.resolve();compiler=args.compiler.resolve();runtime=args.runtime.resolve();report_path=args.report.resolve();report_path.parent.mkdir(parents=True,exist_ok=True);sys.path.insert(0,str(root/'tools'))
from native_qualification import run_command
from narrative_oracle import output
from functional_oracle import check_spec
identity={'compiler':hashlib.sha256(compiler.read_bytes()).hexdigest(),'runtime':hashlib.sha256(runtime.read_bytes()).hexdigest()}
parser=check_spec.create_parser();programs=[]
for name in ['docs/guides/NARRATIVE-COLLECTIONS.md','docs/guides/FUNCTIONAL-CORE.md','docs/guides/NATIVE-WORKFLOW.md']:
 text=(root/name).read_text()
 for i,block in enumerate(re.findall(r'```rava\s*\n(.*?)```',text,re.S),1):programs.append((name+' example '+str(i),block))
for item in json.loads((root/'examples/native/narrative-examples.json').read_text()):programs.append((item['path'],(root/item['path']).read_text()))
temporary=tempfile.TemporaryDirectory(prefix='rava-documented-programs-');folder=Path(temporary.name)
env={k:v for k,v in os.environ.items() if not k.startswith('RAVA_')};env['RAVA_RUNTIME_LIB']=str(runtime)
report={'date':datetime.now(timezone.utc).isoformat(),'identity':identity,'results':[]}
for index,(name,source) in enumerate(programs):
 check_spec.parse_source(parser,source);expected=output(source)
 path=folder/(f'example-{index:02d}.rava');path.write_text(source)
 checks=[]
 for args in [['check',path],['run',path],['reference',path,'--json']]:
  process=run_command([compiler,*args],cwd=root,environment=env,timeout=90)
  assert process.returncode==0 and not process.stderr,(name,args,asdict(process))
  checks.append(asdict(process))
 assert checks[1]['stdout']==expected,(name,checks[1],expected)
 result=json.loads(checks[2]['stdout']);assert result['success'] and result['output']==expected,(name,result,expected)
 report['results'].append({'source':name,'source_sha256':hashlib.sha256(source.encode()).hexdigest(),'expected':expected,'check':checks[0],'native':checks[1],'reference':result})
 print('EXAMPLE',index+1,name,repr(expected[:100]),flush=True)
team=root/'examples/native/narrative-team.rava'
e=run_command([compiler,'explain',team,'--json'],cwd=root,environment=env,timeout=90);assert e.returncode==0 and not e.stderr
explanation=json.loads(e.stdout);rules=[x for x in explanation['narrative'] if x['operation']=='rule'];assert len(rules)==1
assert rules[0]['name']=='valid team' and rules[0]['selector']=='administrator ids'
assert re.fullmatch('[a-f0-9]{64}',rules[0]['fingerprint'])
assert rules[0]['counting_policy'] and rules[0]['threshold'] and rules[0]['dependencies']
report['explanation']=explanation['narrative'];report['checked']=len(programs);report['executed_native_and_reference']=len(programs);report['success']=True
report_path.write_text(json.dumps(report,indent=2,ensure_ascii=False)+'\n')
print('ALL_EXAMPLES_PASSED',len(programs),flush=True)
# Assemble complete packages from the module guide's literal examples.
module_guide=root/'docs/guides/MODULES.md'
text=module_guide.read_text();toml=re.findall(r'```toml\s*\n(.*?)```',text,re.S)[0]
blocks=re.findall(r'```rava(?: illustrative)?\s*\n(.*?)```',text,re.S);assert len(blocks)==3
package_cases=[('module-guide-basic',{'models.rava':blocks[0],'application.rava':blocks[1]},'42\n')]
models='''domain Models
public type Team has
  administrators of List of Int
public def administrators(for team of Team) ret Set of Int =
  return call unique values(in: team's administrators)
'''
for name,ids,expected in [('three-distinct','1, 2, 3','true\n'),('duplicates','1, 1, 2','false\n'),('empty','','false\n'),('two','1, 2','false\n')]:
    application='domain Application\nimport Models as Models\n'+blocks[2]+'\ndef main() ret Bool =\n  let team be Models.Team { administrators: ['+ids+'] }\n  return team satisfies valid team\n'
    package_cases.append(('module-guide-team-'+name,{'models.rava':models,'application.rava':application},expected))
package_results=[]
for name,sources,expected in package_cases:
    directory=folder/name;directory.mkdir();manifest=directory/'rava.toml';manifest.write_text(toml)
    for filename,source in sources.items():check_spec.parse_source(parser,source);(directory/filename).write_text(source)
    calls=[]
    for args in [['check','--manifest',manifest],['run','--manifest',manifest],['reference','--manifest',manifest,'--json'],['lock','--manifest',manifest],['check','--manifest',manifest,'--locked']]:
        p=run_command([compiler,*args],cwd=root,environment=env,timeout=90);assert p.returncode==0 and not p.stderr,(name,args,asdict(p));calls.append(asdict(p))
    assert calls[1]['stdout']==expected,(name,calls[1]['stdout'],expected)
    reference=json.loads(calls[2]['stdout']);assert reference['success'] and reference['output']==expected
    package_results.append({'name':name,'source_document':'docs/guides/MODULES.md','source_sha256':{n:hashlib.sha256(v.encode()).hexdigest() for n,v in sources.items()},'expected':expected,'checks':calls})
    print('PACKAGE_EXAMPLE',name,repr(expected),flush=True)
report['package_examples']=package_results;report['package_programs']=len(package_results);report['total_programs']=len(programs)+len(package_results)
report_path.write_text(json.dumps(report,indent=2,ensure_ascii=False)+'\n')
print('ALL_DOCUMENTED_PROGRAMS_PASSED',report['total_programs'],flush=True)


# Runtime examples use independent launch roots for each engine.
runtime_results=[]
for filename,expected in [('numbers.rava','617/50\n'),('stream.rava','perfect(40)\n'),('stream-owners.rava','true\n')]:
    source=root/'examples/runtime'/filename
    checks=[]
    for command in [['check',source],['run',source],['reference',source,'--json']]:
        p=run_command([compiler,*command],cwd=root,environment=env,timeout=120)
        assert p.returncode==0 and not p.stderr,(filename,command,asdict(p))
        checks.append(asdict(p))
    assert checks[1]['stdout']==expected,(filename,checks[1]['stdout'],expected)
    ref=json.loads(checks[2]['stdout']);assert ref['success'] and ref['output']==expected,(filename,ref)
    runtime_results.append({'name':filename,'expected':expected,'source_sha256':hashlib.sha256(source.read_bytes()).hexdigest(),'checks':checks})
    print('M05_EXAMPLE',filename,repr(expected),flush=True)
for package,expected,grants in [('cells','100000\n',['using=state']),('files','true\n',['input=reader','output=writer'])]:
    checks=[]
    for mode in ['native','reference']:
        launch=folder/(package+'-'+mode);launch.mkdir()
        for suffix in ['rava','toml']:shutil.copy2(root/'examples/runtime'/(package+'.'+suffix),launch/(package+'.'+suffix))
        if package=='files':
            (launch/'data').mkdir();(launch/'data/input.txt').write_bytes('Olá, Rava!\n'.encode())
        manifest=launch/(package+'.toml');cwd=launch/'unrelated-cwd';cwd.mkdir()
        grant_args=[a for g in grants for a in ['--grant',g]]
        if mode=='native':
            executable=launch/'application';build=run_command([compiler,'build','--manifest',manifest,'-o',executable],cwd=cwd,environment=env,timeout=120)
            assert build.returncode==0 and not build.stderr,(package,asdict(build))
            with executable.open('rb') as f:header=f.read(20)
            assert header[:4] in [b'\x7fELF',b'\xcf\xfa\xed\xfe',b'\xfe\xed\xfa\xcf'],header
            if header[:4]==b'\x7fELF':assert int.from_bytes(header[18:20],'little')==183
            clean_env={k:v for k,v in env.items() if not k.startswith('RAVA_')};clean_env['PATH']='/usr/bin:/bin'
            process=run_command([executable,'--manifest',manifest,*grant_args],cwd=cwd,environment=clean_env,timeout=120)
            assert process.returncode==0 and not process.stderr and process.stdout==expected,(package,asdict(process),expected)
            binary={'sha256':hashlib.sha256(executable.read_bytes()).hexdigest(),'bytes':executable.stat().st_size,'format':'ELF64-AArch64' if header[:4]==b'\x7fELF' else 'Mach-O-arm64'}
            if package=='files':
                stored=report_path.parent/'runtime-file-application';shutil.copy2(executable,stored);binary['retained_path']=str(stored)
            checks.append({'mode':mode,'build':asdict(build),'execution':asdict(process),'binary':binary})
        else:
            process=run_command([compiler,'reference','--manifest',manifest,*grant_args,'--json'],cwd=cwd,environment=env,timeout=120)
            assert process.returncode==0 and not process.stderr,(package,asdict(process))
            value=json.loads(process.stdout);assert value['success'] and value['output']==expected,(package,value)
            checks.append({'mode':mode,'execution':asdict(process)})
        if package=='files':
            assert (launch/'data/input.txt').read_bytes()=='Olá, Rava!\n'.encode()
            saved=(launch/'data/output.txt').read_bytes();assert saved==b'updated'
            checks[-1]['persisted']={'byte_count':len(saved),'content_hash':hashlib.sha256(saved).hexdigest()}
    runtime_results.append({'name':package+'.toml','expected':expected,'checks':checks})
    print('M05_PACKAGE',package,repr(expected),flush=True)
report['runtime_examples']=runtime_results;report['total_programs']+=len(runtime_results)
report['success']=True
report['finished_at']=datetime.now(timezone.utc).isoformat()
report_path.write_text(json.dumps(report,indent=2,ensure_ascii=False)+'\n')
temporary.cleanup()
print('ALL_DOCUMENTED_PROGRAMS_PASSED',report['total_programs'],flush=True)
