"""Execute and resume a fixed cross-platform qualification campaign."""
from __future__ import annotations
import argparse
from concurrent.futures import FIRST_COMPLETED, ThreadPoolExecutor, wait
from datetime import datetime, timezone
import json, os, platform, re, signal, subprocess, sys, time, threading
from pathlib import Path
from qualify_service_workflows import sha, save, verify_source

from m06_evidence import SCHEMAS,validate_report
def validate_plan(plan,root):
    if plan.get('version')!=1 or plan.get('milestone')!='M06-05':raise ValueError('unknown campaign contract')
    stages=plan.get('stages')
    if not isinstance(stages,list)or not stages:raise ValueError('campaign is empty')
    seen=set()
    for stage in stages:
        if not isinstance(stage,dict):raise ValueError('stage must be an object')
        name=stage.get('name','')
        if not re.fullmatch(r'[a-z][a-z0-9-]*',name)or name in seen:raise ValueError('invalid or duplicate stage')
        seen.add(name)
        path=Path(stage.get('script',''))
        if path.is_absolute()or '..'in path.parts or root.resolve()not in(root/path).resolve().parents or not(root/path).is_file():raise ValueError('stage script missing or outside repository')
        if stage.get('schema')not in SCHEMAS:raise ValueError('unknown result schema')
        if type(stage.get('expected_passed'))is not int or stage['expected_passed']<=0:raise ValueError('stage requires a positive expected count')
        if type(stage.get('timeout_seconds'))is not int or stage['timeout_seconds']<=0:raise ValueError('stage timeout missing')
        if not isinstance(stage.get('arguments'),list)or any(not isinstance(s,str)for s in stage['arguments']):raise ValueError('arguments must be strings')
    return stages

class ProcessScope:
    """Request cancellation; each executing thread owns settlement of its group."""
    def __init__(self):
        self.cancelled = threading.Event()
        self.lock = threading.Lock()
        self.children = {}

    def add(self, process):
        with self.lock:
            self.children[process.pid] = process

    def remove(self, process):
        with self.lock:
            self.children.pop(process.pid, None)

    def cancel(self):
        # Signal handlers must not wait or acquire a lock interrupted on this thread.
        self.cancelled.set()


def _signal_owned_group(process, number):
    try:
        os.killpg(process.pid, number)
        return True
    except ProcessLookupError:
        return False
    except PermissionError as error:
        # Darwin can report EPERM for a just-exited group. An owned child that
        # is still running is a real signalling failure and must be reported.
        try:
            process.wait(timeout=0.1)
        except subprocess.TimeoutExpired:
            raise error
        return False


def _settle_owned_group(process, grace=0.2):
    """One owner sends TERM/KILL, including after leader exit, and reaps its child."""
    errors = []
    try:
        present = _signal_owned_group(process, signal.SIGTERM)
    except OSError as error:
        errors.append(error)
        present = True
    deadline = time.monotonic() + grace
    while present and time.monotonic() < deadline:
        process.poll()  # Reap the leader without mistaking it for the whole group.
        try:
            present = _signal_owned_group(process, 0)
        except OSError as error:
            errors.append(error)
            break
        if present:
            time.sleep(0.005)
    if present:
        try:
            _signal_owned_group(process, signal.SIGKILL)
        except OSError as error:
            errors.append(error)
    # A group-level failure must not skip the independently owned direct child.
    if errors and process.poll() is None:
        try:
            process.kill()
        except ProcessLookupError:
            pass
        except OSError as error:
            errors.append(error)
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired as error:
        errors.append(error)
    if errors:
        raise errors[0]


def execute_process(command, log, root, env, timeout, scope=None):
    with log.open('xb') as stream:
        process = subprocess.Popen(command, cwd=root, env=env, stdout=stream,
                                   stderr=subprocess.STDOUT, start_new_session=True)
        interrupted = False
        try:
            # Registration belongs inside the protected lifetime as well.
            if scope is not None:
                scope.add(process)
            deadline = time.monotonic() + timeout
            while True:
                interrupted = scope is not None and scope.cancelled.is_set()
                remaining = deadline - time.monotonic()
                if interrupted or remaining <= 0:
                    interrupted = True
                    break
                try:
                    process.wait(timeout=min(0.05, remaining))
                    break
                except subprocess.TimeoutExpired:
                    continue
        except KeyboardInterrupt:
            interrupted = True
        finally:
            try:
                _settle_owned_group(process)
            finally:
                if scope is not None:
                    scope.remove(process)
        return process.returncode, interrupted or (scope is not None and scope.cancelled.is_set())


def resume_stage(row,stage,command,out,root):
    if type(row.get('exit_code'))is not int or row['exit_code']!=0 or row.get('timed_out')is not False:raise ValueError('retained process did not complete successfully')
    if row.get('status')!='passed'or row.get('name')!=stage['name']or row.get('command')!=command or row.get('script_sha256')!=sha(root/stage['script']):raise ValueError('stage resume identity differs')
    for field in ('report','log'):
        relative=Path(row[field])
        if relative.is_absolute()or '..'in relative.parts:raise ValueError('invalid retained evidence path')
        p=out/relative
        if p.is_symlink()or not p.is_file()or sha(p)!=row[field+'_sha256']:raise ValueError('retained '+field+' changed')
    counts=validate_report(json.loads((out/row['report']).read_text()),stage)
    if counts!=row['counts']:raise ValueError('retained summary changed')
    return row

def main(argv=None):
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--workspace',type=Path,default=Path.cwd());p.add_argument('--compiler',type=Path,required=True);p.add_argument('--runtime',type=Path,required=True)
    p.add_argument('--source-manifest',type=Path,required=True);p.add_argument('--report-dir',type=Path,required=True)
    p.add_argument('--plan',type=Path,default=Path(__file__).parent/'verification/m06/campaign.json');p.add_argument('--workers',type=int,default=2);p.add_argument('--resume',action='store_true');p.add_argument('--only',action='append',default=[])
    args=p.parse_args(argv);root=args.workspace.resolve();out=args.report_dir.resolve();compiler=args.compiler.resolve();runtime=args.runtime.resolve()
    if not 1<=args.workers<=2:raise ValueError('use one or two independent campaign workers')
    plan=json.loads(args.plan.read_text());stages=validate_plan(plan,root)
    if args.only:
        selected=set(args.only)
        if not selected<={s['name']for s in stages}:raise ValueError('unknown stage selection')
        stages=[s for s in stages if s['name']in selected]
    source=json.loads(args.source_manifest.read_text());identity={'compiler':sha(compiler),'runtime':sha(runtime)}
    values={'workspace':str(root),'compiler':str(compiler),'runtime':str(runtime),'compiler_hash':identity['compiler'],'runtime_hash':identity['runtime']}
    def command(stage):return [sys.executable,'-B',stage['script'],*[s.format(**values)for s in stage['arguments']],'--report',str(out/(stage['name']+'.json'))]
    binding={'source_commit':source['commit'],'source_manifest_sha256':sha(args.source_manifest),'artifacts':identity,'plan_sha256':sha(args.plan),'selected_stages':[s['name']for s in stages]}
    def verify():
        verify_source(root,source)
        if identity!={'compiler':sha(compiler),'runtime':sha(runtime)}:raise ValueError('fixed compiler/runtime changed')
    verify()
    report={**binding,'status':'running','started_at':datetime.now(timezone.utc).isoformat(),'platform':platform.platform(),'stages':[],'workers':args.workers}
    if args.resume:
        previous=json.loads((out/'campaigns.json').read_text())
        if any(previous.get(k)!=v for k,v in binding.items()):raise ValueError('campaign resume identity differs')
        old={r['name']:r for r in previous['stages']}
        if len(old)!=len(previous['stages'])or not set(old)<={s['name']for s in stages}:raise ValueError('duplicate or unexpected prior stages')
        for s in stages:
            if s['name']in old:report['stages'].append(resume_stage(old[s['name']],s,command(s),out,root))
        report['started_at']=previous['started_at']
    else:out.mkdir(parents=True,exist_ok=False)
    save(out/'campaigns.json',report)
    env={k:v for k,v in os.environ.items()if not k.startswith('RAVA_')};env.update(CARGO_NET_OFFLINE='true',CARGO_BUILD_JOBS='1',PYTHONDONTWRITEBYTECODE='1',RAVA_RUNTIME_LIB=str(runtime))
    if 'RAVA_CLANG'in os.environ:env['RAVA_CLANG']=os.environ['RAVA_CLANG']
    temporary=root/'target/qualification/m06-campaign-temporary';temporary.mkdir(parents=True,exist_ok=True);env['TMPDIR']=str(temporary)
    done_names={r['name']for r in report['stages']};pending=iter(s for s in stages if s['name']not in done_names)
    def run(stage):
        name=stage['name'];log=out/(name+'.log');result=out/(name+'.json');cmd=command(stage);started=time.monotonic()
        row={'name':name,'command':cmd,'script_sha256':sha(root/stage['script']),'status':'failed','report':result.name,'log':log.name}
        print('START',name,flush=True)
        try:
            verify()
            if scope.cancelled.is_set():raise ValueError('campaign interrupted before stage admission')
            code,timed_out=execute_process(cmd,log,root,env,stage['timeout_seconds'],scope);row.update(exit_code=code,timed_out=timed_out)
            verify()
            if code!=0 or timed_out:raise ValueError('campaign process failed or timed out')
            row['counts']=validate_report(json.loads(result.read_text()),stage);row['status']='passed'
        except Exception as error:row['error']=str(error)
        row.update(elapsed_seconds=round(time.monotonic()-started,3),report_sha256=sha(result)if result.is_file()else None,log_sha256=sha(log)if log.is_file()else None)
        print('END',name,row['status'],row.get('counts',row.get('error')),flush=True);return row
    failed=False
    scope=ProcessScope()
    old_handlers={number:signal.getsignal(number)for number in (signal.SIGINT,signal.SIGTERM)}
    for number in old_handlers:signal.signal(number,lambda signum,frame:scope.cancel())
    with ThreadPoolExecutor(max_workers=args.workers)as pool:
        active={}
        for _ in range(args.workers):
            stage=next(pending,None)
            if stage:active[pool.submit(run,stage)]=stage
        while active:
            ready,_=wait(active,return_when=FIRST_COMPLETED)
            for future in ready:
                stage=active.pop(future);row=future.result();report['stages'].append(row);failed|=row['status']!='passed';save(out/'campaigns.json',report)
            if not failed and not scope.cancelled.is_set():
                while len(active)<args.workers:
                    stage=next(pending,None)
                    if stage is None:break
                    active[pool.submit(run,stage)]=stage
    for number,handler in old_handlers.items():signal.signal(number,handler)
    failed |= scope.cancelled.is_set()
    report['interrupted']=scope.cancelled.is_set()
    complete={r['name']for r in report['stages']}=={s['name']for s in stages}
    report.update(status='passed'if complete and not failed else'failed',finished_at=datetime.now(timezone.utc).isoformat(),unstarted=[s['name']for s in stages if s['name']not in{r['name']for r in report['stages']}])
    if report['status']=='passed':report['counts']={'passed':sum(r['counts']['passed']for r in report['stages']),'failed':0,'skipped':0}
    verify();save(out/'campaigns.json',report);print('CAMPAIGN',report['status'],report.get('counts'),flush=True);return 0 if report['status']=='passed'else 1
if __name__=='__main__':raise SystemExit(main())
