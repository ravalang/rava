"""Qualify the assembled M06 language, media and complete programs on one platform."""
from __future__ import annotations
import argparse,json,os,subprocess,sys,re
from datetime import datetime,timezone
from pathlib import Path
from qualify_service_workflows import save,sha,verify_source
from m06_campaign import execute_process

def main(argv=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--workspace',type=Path,default=Path.cwd());parser.add_argument('--source-manifest',type=Path,required=True)
    parser.add_argument('--report-dir',type=Path,required=True);parser.add_argument('--timeout',type=int,default=10800)
    args=parser.parse_args(argv);root=args.workspace.resolve();out=args.report_dir.resolve();manifest=args.source_manifest.resolve()
    if out.exists():raise ValueError('choose an absent qualification directory')
    source=json.loads(manifest.read_text());verify_source(root,source)
    command=[sys.executable,'-B',str(root/'tools/qualify_tasks.py'),'--workspace',str(root),'--source-manifest',str(manifest),'--report-dir',str(out),'--timeout',str(min(args.timeout,3600))]
    result=subprocess.run(command,cwd=root)
    record=json.loads((out/'run.json').read_text())
    if result.returncode or record['status']!='passed':return result.returncode or 1
    save(out/'platform-gate.json',record)
    record.update(status='running',milestone='M06-05',integration_started_at=datetime.now(timezone.utc).isoformat())
    save(out/'run.json',record)
    try:
        pair=out/'pair';campaign=out/'campaigns'
        programs=root/'tools/verification/m06/programs'
        commands=[
            ([sys.executable,'-B','-m','unittest','discover','-s',str(programs),'-p','test_*.py'],'program-harness.log'),
            ([sys.executable,'-u','-B',str(programs/'run_programs.py'),'--compiler',str(pair/'rava'),'--runtime',str(pair/'librava_runtime.a'),'--source-commit',source['commit'],'--clang',os.environ.get('RAVA_CLANG','clang'),'--report',str(out/'independent-programs.json')],'independent-programs.log'),
            ([sys.executable,'-B',str(programs/'audit_programs.py'),'--report',str(out/'independent-programs.json'),'--cases',str(programs/'cases.json'),'--output',str(out/'independent-programs-audit.json')],'program-audit.log'),
        ]
        for command,name in commands:
            code,timed_out=execute_process(command,out/name,root,os.environ,300)
            if code or timed_out:raise ValueError('independent complete-program qualification failed: '+name)
        audited=json.loads((out/'independent-programs-audit.json').read_text())
        if audited.get('status')!='passed'or audited.get('programs')!=12 or audited.get('failed')or audited.get('skipped'):raise ValueError('independent program matrix incomplete')
        record['independent_programs']=audited
        record['media_harness_tests']={}
        for area,expected in [('json',14),('text',12),('markup',17),('boundaries',16)]:
            command=[sys.executable,'-B','-m','unittest','discover','-s',str(root/'tools/verification/media'/area),'-p','test_*.py']
            log=out/('media-'+area+'-harness.log')
            code,timed_out=execute_process(command,log,root,os.environ,60)
            text=log.read_text()
            if code or timed_out or not re.search(r'Ran '+str(expected)+r' tests',text)or '\nOK\n'not in text:
                raise ValueError('portable '+area+' harness failed')
            record['media_harness_tests'][area]=expected
        command=[sys.executable,'-u','-B',str(root/'tools/m06_campaign.py'),'--workspace',str(root),'--compiler',str(pair/'rava'),'--runtime',str(pair/'librava_runtime.a'),'--source-manifest',str(manifest),'--report-dir',str(campaign)]
        code,timed_out=execute_process(command,out/'campaign-driver.log',root,os.environ,args.timeout)
        review=json.loads((campaign/'campaigns.json').read_text())
        if code or timed_out or review['status']!='passed':raise ValueError('integrated campaign failed; inspect campaign reports')
        if review['source_commit']!=source['commit']:raise ValueError('campaign source identity differs')
        for name,key in [('rava','compiler'),('librava_runtime.a','runtime')]:
            if sha(pair/name)!=record['artifacts'][name]['sha256']or review['artifacts'][key]!=record['artifacts'][name]['sha256']:raise ValueError('integrated executable identity differs')
        verify_source(root,source)
        record.update(status='passed',campaign_counts=review['counts'],campaign_stages=len(review['stages']),campaign_manifest_sha256=review['plan_sha256'],campaign_report='campaigns/campaigns.json',campaign_report_sha256=sha(campaign/'campaigns.json'))
    except Exception as error:record.update(status='failed',error=str(error))
    record['integration_finished_at']=datetime.now(timezone.utc).isoformat()
    record['records']={str(p.relative_to(out)):sha(p)for p in out.iterdir()if p.is_file()and p.name!='run.json'}
    save(out/'run.json',record)
    print(json.dumps({k:record[k]for k in ['status','source_commit','gate_counts','task_counts','workflow_counts','campaign_stages','campaign_counts','error']if k in record},indent=2),flush=True)
    return 0 if record['status']=='passed'else 1
if __name__=='__main__':raise SystemExit(main())
