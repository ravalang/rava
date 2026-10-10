"""Qualify Markdown->Html->Ui->FileWrite, with an application URL grant."""
from __future__ import annotations
from dataclasses import asdict
from datetime import datetime,timezone
from pathlib import Path
import argparse,hashlib,json,os,sys,tempfile
ROOT=next(p for p in Path(__file__).resolve().parents if (p/'tools/native_qualification.py').exists())
sys.path.insert(0,str(ROOT/'tools'));from native_qualification import run_command
sys.path.insert(0,str(ROOT/'tools/verification/media/markup'));from driver import markdown_tree
MANIFEST='''[project]
name="markup-report"
language="0.0.1"
unicode="16.0.0"
markdown="commonmark-0.31.2-safe"
[grants.urls]
kind="application_urls"
root="/reports/"
maximum_bytes=4096
[grants.writer]
kind="file-write"
root="data"
maximum_bytes=1048576
persistence="durable"
[modules]
Report="report.rava"
'''
EXPECTED='<article><section><h1>Review</h1><a href="/reports/42">Open report</a><h2>Notes</h2><p>Prepared for Lina.</p></section></article>'
def sha(p):return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def main():
 ap=argparse.ArgumentParser();ap.add_argument('--compiler',type=Path,required=True);ap.add_argument('--runtime',type=Path,required=True);ap.add_argument('--report',type=Path,required=True);a=ap.parse_args()
 compiler=a.compiler.resolve();runtime=a.runtime.resolve();source=Path(__file__).with_name('report.rava').read_text()
 identity={'compiler':sha(compiler),'runtime':sha(runtime)};record={'scope':'Markup report with Markdown Html JSX ApplicationUrls and durable FileWrite','artifacts':identity,'source':source,'manifest':MANIFEST,'started_at':datetime.now(timezone.utc).isoformat(),'status':'running','processes':[]}
 try:
  with tempfile.TemporaryDirectory(prefix='rava-markup-persistence-') as temp:
   root=Path(temp);(root/'report.rava').write_text(source);manifest=root/'rava.toml';manifest.write_text(MANIFEST);(root/'data').mkdir()
   exe=root/'report';env={k:v for k,v in os.environ.items() if not k.startswith('RAVA_')};env['RAVA_RUNTIME_LIB']=str(runtime)
   def invoke(command,cwd=root,environment=env):
    p=run_command(command,cwd=cwd,environment=environment,timeout=90);record['processes'].append(asdict(p));assert p.completed and p.returncode==0 and not p.stderr,(p.returncode,p.stdout[:500],p.stderr[:1000]);return p
   invoke([compiler,'check','--manifest',manifest]);invoke([compiler,'build','--manifest',manifest,'-o',exe])
   args=['--manifest',str(manifest),'--grant','routes=urls','--grant','output=writer']
   reference=invoke([compiler,'reference',*args]);assert reference.stdout.startswith('perfect(')
   path=root/'data/report.html';expected=path.read_bytes();assert markdown_tree(expected.decode())==markdown_tree(EXPECTED)
   path.unlink();moved=root/'relocated';moved.mkdir();exe.rename(moved/'report');exe=moved/'report'
   clean={k:v for k,v in env.items() if not k.startswith('RAVA_')};clean['PATH']='/usr/bin:/bin'
   native=invoke([exe,*args],cwd=moved,environment=clean);assert native.stdout==reference.stdout
   assert path.read_bytes()==expected
   again=invoke([exe,*args],cwd=moved,environment=clean);assert again.stdout=='imperfect(FileWriteIssue.AlreadyExists)\n';assert path.read_bytes()==expected
   assert (root/'report.rava').read_text()==source and manifest.read_text()==MANIFEST
   record.update(receipt=reference.stdout,content_sha256=hashlib.sha256(expected).hexdigest(),content_bytes=len(expected),rendered_html=expected.decode(),create_only_result=again.stdout)
  assert {'compiler':sha(compiler),'runtime':sha(runtime)}==identity
  record.update(status='passed',counts={'passed':1,'failed':0,'skipped':0})
 except Exception as e:record.update(status='failed',error=str(e),counts={'passed':0,'failed':1,'skipped':0})
 record['finished_at']=datetime.now(timezone.utc).isoformat();a.report.parent.mkdir(parents=True,exist_ok=True);a.report.write_text(json.dumps(record,indent=2,ensure_ascii=False)+'\n');print(record['status'],record.get('error',''));return int(record['status']!='passed')
if __name__=='__main__':raise SystemExit(main())
