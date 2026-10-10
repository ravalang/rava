"""Measure scalar tail-root retention against an identified control runtime."""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import platform
import sys
import time
from datetime import datetime, timezone
from benchmark import (CORPUS, STORAGE_LIMIT, clean_env, require_output, retained_size,
                       run_process, save, sha, source_identity, summarize, text_command)

SAMPLES, WARMUPS = 15, 2


def decision(cases):
    if {c['id'] for c in cases} != {n for n, _, _ in CORPUS}:
        raise ValueError('runtime comparison corpus incomplete')
    failures=[]; improvement=None
    for case in cases:
        before, after = [case['variants'][v] for v in ['control','candidate']]
        if any(len(v['samples']) != SAMPLES for v in [before, after]):
            raise ValueError('runtime comparison samples incomplete')
        x,y=before['median_ns'],after['median_ns']
        if case['id']=='tail-sum':
            improvement=(1-y/x)*100
            if y > .95*x: failures.append('tail-sum improvement below 5%')
            if x-y <= 2*(before['mad_ns']+after['mad_ns']): failures.append('tail-sum improvement below combined MAD threshold')
        elif y-x > max(.10*x,2_000_000): failures.append(case['id']+': execution regression')
        a=max(s['peak_rss_bytes'] for s in before['samples']);b=max(s['peak_rss_bytes'] for s in after['samples'])
        if b-a > max(.10*a,2*1024*1024):failures.append(case['id']+': peak RSS regression')
    return dict(adopt=not failures,tail_sum_improvement_percent=improvement,failures=failures)


def main(argv=None):
    p=argparse.ArgumentParser(description=__doc__)
    for flag in ['workspace','source-manifest','compiler','control-runtime','candidate-runtime','candidate-workspace','output']:
        p.add_argument('--'+flag,type=Path,required=True)
    p.add_argument('--candidate-source-manifest',type=Path)
    a=p.parse_args(argv);root=a.workspace.resolve();out=a.output.resolve();out.mkdir(parents=True,exist_ok=False)
    env=clean_env();report=dict(status='running',started_at=datetime.now(timezone.utc).isoformat(),cases=[],platform=platform.platform(),runner_sha256=sha(__file__),runner_dependencies={'benchmark':sha(sys.modules['benchmark'].__file__)})
    save(out/'report.json',report)
    try:
        inputs=source_identity(root,a.source_manifest)
        candidate=source_identity(a.candidate_workspace.resolve(),a.candidate_source_manifest)
        save(out/'inputs.json',inputs);save(out/'candidate-source.json',candidate)
        report['source']={k:v for k,v in inputs.items() if k!='files'}
        report['candidate_source']={k:v for k,v in candidate.items() if k!='files'}
        compiler=a.compiler.resolve();runtimes={'control':a.control_runtime.resolve(),'candidate':a.candidate_runtime.resolve()}
        report['artifacts']={str(path):sha(path) for path in [compiler,*runtimes.values()]}
        report['clang']=text_command([env.get('RAVA_CLANG','clang'),'--version'],root,env)
        report['plan']=dict(samples=SAMPLES,warmups=WARMUPS,native_flags=['-O0'],criterion='tail-sum at least 5% faster, no regression above 10%',order='alternating control/candidate')
        binaries=out/'binaries';binaries.mkdir();deadline=time.monotonic()+1800
        def invoke(command,log,extra=None):
            remaining=deadline-time.monotonic()
            if remaining<=0 or retained_size(out)>=STORAGE_LIMIT-1024*1024:raise ValueError('runtime comparison campaign limit')
            return run_process(command,root,{**env,**(extra or {})},log,min(180,remaining))
        for name,relative,expected in CORPUS:
            source=root/relative
            _,raw,err=invoke([compiler,'reference',source,'--json'],out/name/'reference')
            reference=json.loads(raw)
            if err or not reference['success']:raise ValueError('reference failure')
            require_output(reference['output'].encode(),expected)
            case=dict(id=name,source_sha256=sha(source),variants={});report['cases'].append(case)
            for label,runtime in runtimes.items():
                executable=binaries/(name+'-'+label)
                built,raw,err=invoke([compiler,'build',source,'-o',executable],out/name/label/'build',{'RAVA_RUNTIME_LIB':str(runtime)})
                if raw or err:raise ValueError('unexpected native build output')
                case['variants'][label]=dict(build=built,binary_sha256=sha(executable),binary_bytes=executable.stat().st_size,samples=[],warmups=[])
            for index in range(WARMUPS+SAMPLES):
                for label in (['control','candidate'] if index%2==0 else ['candidate','control']):
                    sample,raw,err=invoke([binaries/(name+'-'+label)],out/name/label/str(index))
                    if err:raise ValueError('unexpected native stderr')
                    require_output(raw,expected);sample['iterations']=1
                    case['variants'][label]['warmups' if index<WARMUPS else 'samples'].append(sample)
                    save(out/'report.json',report)
            for label,row in case['variants'].items():
                row.update(summarize(row['samples']));(binaries/(name+'-'+label)).unlink()
            print(name+': '+', '.join(v+'='+str(round(case['variants'][v]['median_ns']/1e6,3))+' ms' for v in runtimes),flush=True)
        if inputs!=source_identity(root,a.source_manifest) or candidate!=source_identity(a.candidate_workspace.resolve(),a.candidate_source_manifest):raise ValueError('comparison source changed')
        for path,expected in report['artifacts'].items():
            if sha(path)!=expected:raise ValueError('comparison artifact changed')
        report.update(status='passed',decision=decision(report['cases']))
    except (Exception,KeyboardInterrupt) as error:report.update(status='failed',error=str(error) or type(error).__name__)
    finally:
        if (out/'binaries').is_dir():
            for path in (out/'binaries').iterdir():
                if path.is_file():path.unlink()
        report['finished_at']=datetime.now(timezone.utc).isoformat();save(out/'report.json',report)
    print(json.dumps({k:report[k] for k in ['status','decision','error'] if k in report},indent=2),flush=True)
    return 0 if report['status']=='passed' else 1

if __name__=='__main__':raise SystemExit(main())
