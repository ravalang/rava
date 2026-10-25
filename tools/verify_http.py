#!/usr/bin/env python3
"""Exercise Design 159 through actual native/reference programs and owned loopback servers."""
from __future__ import annotations
import argparse
from concurrent.futures import ThreadPoolExecutor
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import tempfile
import threading
import time
import traceback

ROOT = Path(__file__).resolve().parents[1]

CLIENT = '''domain Application
import Rava.HttpClient as Client
import Rava.Url as Url
import Rava.IO as IO

def main(using web of Client.HttpGrant) ret Outcome of Client.Exchange because Client.ExchangeFailure requires [Network] =
  let url be when call Url.parse url(from: "BASE/start")
    is perfect with value then
      yield value
    is imperfect with _ then
      return call main(using: web)
  let jar be when call Client.cookie jar(limits: call Client.default cookie limits())
    is perfect with value then
      yield value
    is imperfect with _ then
      return call main(using: web)
  let encoded be call Client.cookie jar bytes(of: jar)
  let restored be when call Client.read cookie jar(from: encoded)
    is perfect with value then
      yield call Client.merge cookie jars(left: jar, right: value)
    is imperfect with _ then
      yield jar
  let options be call Client.exchange options(follow: true, cookies: present with restored)
  let request be Client.Request {method: Client.Method.Get, url: url, headers: [], body: call encode utf8(from: "")}
  return call Client.send exchange(request: request, options: options, using: web, wait: IO.Wait.Unbounded)
'''
MANUAL = '''domain Application
import Rava.HttpServer as Server
import Rava.IO as IO

def main(on listener of Server.HttpListener) ret Outcome of Unit because Server.ServerIssue requires [Network] =
  when call Server.accept request(on: listener, wait: IO.Wait.Unbounded)
    is imperfect with issue then
      return imperfect with issue
    is perfect with accepted then
      when accepted
        is Server.Acceptance.Idle then
          return call main(on: listener)
        is Server.Acceptance.Stopped then
          return perfect with ()
        is Server.Acceptance.Arrived with arrival then
          perform (call Server.respond(to: arrival.reply, with: call Server.text response(content: "manual", status: 200)))?
          return call Server.stop serving(on: listener)
'''
ADVERSE = '''domain Application
import Rava.HttpServer as Server

def spin() ret String =
  return call spin()
def fault() ret String =
  let invalid be 1000000000 * 1000000000
  return "${invalid}"
def answer(request request of Server.Request, with context of String) ret Server.Response =
  let body be when request.path is "/fault" then call fault() otherwise when request.path is "/slow" then call spin() otherwise context
  return call Server.text response(content: body, status: 200)
def main(on listener of Server.HttpListener) ret Outcome of Server.ServeReport because Server.ServerIssue requires [Network] =
  return call Server.serve(on: listener, with: "healthy", handling: function answer)
'''


def verify(root, compiler, runtime, payload, checks):
    with tempfile.TemporaryDirectory(prefix='rava-http-qualification-') as temporary:
        work=Path(temporary)
        env={k:v for k,v in os.environ.items() if not k.startswith('RAVA_') or k=='RAVA_CLANG'}
        env['RAVA_RUNTIME_LIB']=str(runtime)
        env['RAVA_STANDARD_LIBRARY']=str(work/'stdlib')
        subprocess.run([str(payload),'--write',env['RAVA_STANDARD_LIBRARY']],env=env,check=True,capture_output=True,timeout=30)
        def command(args, *, success=True):
            result=subprocess.run([str(compiler),*map(str,args)],cwd=work,env=env,capture_output=True,timeout=120)
            text=result.stdout.decode(errors='replace');error=result.stderr.decode(errors='replace')
            if success and result.returncode:raise AssertionError(error or text)
            if not success and not result.returncode:raise AssertionError('Expected refusal: '+str(args))
            return text,error
        def record(case,engine,started):
            checks.append(dict(case=case,engine=engine,status='passed',seconds=round(time.monotonic()-started,3)))
            print(json.dumps(checks[-1]), flush=True)
        def source(name,text):
            path=work/(name+'.rava');path.write_text(text);return path
        def server_policy(port,count=None,request_seconds=30):
            text=f'schema = 2\nprofile = "local-v1"\n[bindings]\non = "server"\n[grants.server]\nkind = "http-server"\nlisten = ["127.0.0.1:{port}"]\npeers = ["loopback"]\nworkers = 6\ndrain_seconds = 2\n'
            if count is not None:text+=f'maximum_requests = {count}\n'
            text+=f'request_timeout_seconds = {request_seconds}\n'
            path=work/'server.toml';path.write_text(text);return path
        def reserve():
            with socket.socket() as sock:sock.bind(('127.0.0.1',0));return sock.getsockname()[1]
        def request(port,path='/',method='GET'):
            connection=http.client.HTTPConnection('127.0.0.1',port,timeout=5)
            try:
                connection.request(method,path);response=connection.getresponse();body=response.read();return response.status,body,dict(response.getheaders())
            finally:connection.close()
        def serving(engine, program, count, actions, *, terminate=False, request_seconds=30, maximum_bits=None):
            port=reserve();policy=server_policy(port,count,request_seconds)
            with (work/'server.log').open('w+b') as log:
                child_env={**env, **({"RAVA_MAX_BITS":str(maximum_bits)} if maximum_bits else {})}
                child=subprocess.Popen([str(compiler),engine,str(program),'--grants',str(policy)],cwd=work,env=child_env,stdout=log,stderr=log)
                try:
                    deadline=time.monotonic()+120
                    while True:
                        if child.poll() is not None:log.seek(0);raise AssertionError(log.read().decode())
                        try:
                            first=request(port);break
                        except (OSError,http.client.HTTPException):
                            if time.monotonic()>deadline:raise
                            time.sleep(.03)
                    assert first[0]==200,first
                    actions(port)
                    if terminate:child.send_signal(signal.SIGTERM)
                    code=child.wait(timeout=15);log.seek(0);output=log.read().decode()
                    assert code==0,(code,output)
                    assert 'perfect(' in output,output
                    if terminate:assert 'StopReason.Signal' in output,output
                finally:
                    if child.poll() is None:
                        child.terminate()
                        try:child.wait(timeout=10)
                        except subprocess.TimeoutExpired:child.kill();child.wait()
        example=(root/'examples/http-server/application.rava').read_text()
        server=source('routes',example)
        command(['check',server])
        manual=source('manual',MANUAL)
        command(['check',manual])
        command(['check',source('client-check',CLIENT.replace('BASE','http://127.0.0.1'))])
        adverse=source('adverse',ADVERSE)
        command(['check',adverse])
        for name in ('http-server','http-exchange'):
            project=work/name;project.mkdir()
            for file in ('application.rava','rava.toml','launch.toml'):
                (project/file).write_bytes((root/'examples'/name/file).read_bytes())
            command(['lock','--manifest',project/'rava.toml'])
            command(['check','--manifest',project/'rava.toml'])
        for engine in ('reference','run'):
            started=time.monotonic()
            def actions(port):
                with ThreadPoolExecutor(max_workers=12) as pool:
                    replies=list(pool.map(lambda n:request(port,f'/echo/item{n}'),range(99)))
                failures=[(n,status,body) for n,(status,body,_) in enumerate(replies)
                          if status!=200 or body!=f'/echo/item{n}'.encode()]
                assert not failures,failures[:3]
            serving(engine,server,100,actions)
            record('100 requests with typed routes and isolated handlers',engine,started)
            started=time.monotonic()
            def routes(port):
                assert request(port,'/echo/a%2Fb')[0:2]==(200,b'/echo/a%2Fb')
                assert request(port,'/',method='HEAD')[0:2]==(200,b'')
                status,_,headers=request(port,'/',method='OPTIONS');assert status==204 and 'GET' in headers.get('allow','')
                assert request(port,'/',method='POST')[0]==405
                assert request(port,'/missing')[0]==404
            serving(engine,server,None,routes,terminate=True)
            record('encoded routing HEAD OPTIONS 404 405 and graceful signal',engine,started)
            started=time.monotonic();serving(engine,manual,None,lambda _:None)
            record('manual accept affine response and stop',engine,started)
            started=time.monotonic()
            def faults(port):
                with ThreadPoolExecutor(max_workers=3) as pool:
                    slow=pool.submit(request,port,'/slow')
                    failed=pool.submit(request,port,'/fault')
                    assert request(port)[0:2]==(200,b'healthy')
                    assert failed.result()[0]==500
                    assert slow.result()[0] in (500,503)
                assert request(port)[0:2]==(200,b'healthy')
            serving(engine,adverse,None,faults,terminate=True,request_seconds=1,maximum_bits=32)
            record('faulting and bounded slow handlers preserve healthy requests',engine,started)
        # Specialization must propagate callback effects and reject task-local captures.
        basic='''domain Application
import Rava.HttpServer as Server

def answer(request request of Server.Request, with context of String) ret Server.Response requires [Clock] =
  return call Server.text response(content: context, status: 200)
def main(on listener of Server.HttpListener) ret Outcome of Server.ServeReport because Server.ServerIssue requires [Network] =
  return call Server.serve(on: listener, with: "ok", handling: function answer)
'''
        started=time.monotonic();_,error=command(['check',source('effect-refusal',basic)],success=False)
        assert 'Clock' in error,error
        command(['check',source('effect-accepted',basic.replace('requires [Network] =','requires [Network, Clock] ='))])
        record('handler effects propagate through serve','compiler',started)
        started=time.monotonic()
        annotated=basic.replace('requires [Network] =','requires [Network, Clock] =')
        for name,program in [('handler-value',annotated.replace('handling: function answer','handling: 42')),
                             ('handler-labels',annotated.replace('request request of Server.Request','input request of Server.Request'))]:
            _,error=command(['check',source(name,program)],success=False)
            assert 'HTTP handler' in error,error
        operation=next(line for line in MANUAL.splitlines() if 'perform (call Server.respond' in line)
        repeated=MANUAL.replace(operation,operation+'\n'+operation)
        _,error=command(['check',source('reply-reuse',repeated)],success=False)
        assert 'reply' in error,error
        record('invalid handler types labels and reply reuse refused','compiler',started)
        cells=basic.replace('context of String','context of Cell of (Int)').replace(' requires [Clock]','').replace('content: context','content: "ok"').replace('on listener of Server.HttpListener) ret Outcome','on listener of Server.HttpListener, using state of State) ret Outcome').replace('requires [Network] =\n  return','requires [Network, State] =\n  let cell be call new cell(value: 0, using: state)\n  return').replace('with: "ok", handling:','with: cell, handling:')
        started=time.monotonic();_,error=command(['check',source('cell-refusal',cells)],success=False)
        assert 'Cell' in error or 'task-local' in error,error
        record('task-local handler context refused','compiler',started)
        # A caller may reach serve through an imported generic helper without
        # directly importing HttpServer. Its retained row still owns the capture check.
        started=time.monotonic();project=work/'imported-server';project.mkdir()
        (project/'rava.toml').write_text('[project]\nname = "imported-server"\nlanguage = "0.0.3"\nunicode = "16.0.0"\nmarkdown = "commonmark-0.31.2-safe"\n[grants]\n[standard]\nmodules = ["Rava.HttpServer"]\n[modules]\nApplication = "application.rava"\nHelpers = "helpers.rava"\n')
        (project/'helpers.rava').write_text('domain Helpers\nimport Rava.HttpServer as Server\npublic alias HttpListener to Server.HttpListener\npublic alias Request to Server.Request\npublic alias Response to Server.Response\npublic alias ServeReport to Server.ServeReport\npublic alias ServerIssue to Server.ServerIssue\npublic def reply(content of String) ret Response =\n  return call Server.text response(content: content, status: 200)\npublic def serve with any C(on listener of HttpListener, with context of C, handling handler of Function (request of Request, with of C) ret (Response) requires []) ret Outcome of ServeReport because ServerIssue requires [Network] =\n  return call Server.serve(on: listener, with: context, handling: handler)\n')
        (project/'application.rava').write_text('domain Application\nimport Helpers as Helpers\ndef answer(request request of Helpers.Request, with context of String) ret Helpers.Response =\n  return call Helpers.reply(content: context)\ndef main(on listener of Helpers.HttpListener) ret Outcome of Helpers.ServeReport because Helpers.ServerIssue requires [Network] =\n  return call Helpers.serve(on: listener, with: "ok", handling: function answer)\n')
        command(['lock','--manifest',project/'rava.toml'])
        command(['check','--manifest',project/'rava.toml'])
        caller=(project/'application.rava').read_text()
        caller=caller.replace('context of String','context of Cell of (Int)').replace('content: context','content: "ok"').replace('on listener of Helpers.HttpListener) ret Outcome','on listener of Helpers.HttpListener, using state of State) ret Outcome').replace('requires [Network] =\n  return','requires [Network, State] =\n  let cell be call new cell(value: 0, using: state)\n  return').replace('with: "ok", handling:','with: cell, handling:')
        (project/'application.rava').write_text(caller)
        _,error=command(['lock','--manifest',project/'rava.toml'],success=False)
        assert 'Cell' in error or 'task-local' in error,error
        record('imported generic serving helper checks its caller context','compiler',started)
        class Endpoint(BaseHTTPRequestHandler):
            def log_message(self,*args):pass
            def do_GET(self):
                if self.path=='/start':
                    self.send_response(302);self.send_header('Location','/final');self.send_header('Set-Cookie','session=verified; Path=/; HttpOnly');body=b''
                else:
                    assert self.headers.get('Cookie')=='session=verified',self.headers
                    self.send_response(200);body=b'cookie exchange verified'
                self.send_header('Content-Length',str(len(body)));self.end_headers();self.wfile.write(body)
        endpoint=ThreadingHTTPServer(('127.0.0.1',0),Endpoint);thread=threading.Thread(target=endpoint.serve_forever,daemon=True);thread.start()
        try:
            base=f'http://127.0.0.1:{endpoint.server_port}';program=source('client',CLIENT.replace('BASE',base));policy=work/'client.toml'
            policy.write_text(f'schema = 2\nprofile = "local-v1"\n[bindings]\nusing = "web"\n[grants.web]\nkind = "http-client"\norigins = ["{base}"]\nschemes = ["http"]\nmethods = ["GET"]\nactions = ["request", "receive-body"]\naddress_classes = ["loopback"]\n')
            for engine in ('reference','run'):
                started=time.monotonic();output,_=command([engine,program,'--grants',policy]);assert output.startswith('perfect(') and 'RedirectHop' in output and 'status: 200' in output,output
                record('explicit redirects cookies merge persistence and final response',engine,started)
        finally:endpoint.shutdown();endpoint.server_close();thread.join(timeout=5)
    return dict(schema='rava.http-qualification',version=1,status='passed',checks=checks)


def main(argv=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--workspace',type=Path,default=ROOT)
    parser.add_argument('--compiler',type=Path,required=True)
    parser.add_argument('--runtime',type=Path,required=True)
    parser.add_argument('--payload-tool',type=Path,required=True)
    parser.add_argument('--report',type=Path,required=True)
    args=parser.parse_args(argv)
    started=time.monotonic();checks=[]
    try:result=verify(args.workspace.resolve(),args.compiler.resolve(),args.runtime.resolve(),args.payload_tool.resolve(),checks)
    except Exception as error:result=dict(schema='rava.http-qualification',version=1,status='failed',error=str(error),traceback=traceback.format_exc(),checks=checks)
    result['seconds']=round(time.monotonic()-started,3)
    args.report.parent.mkdir(parents=True,exist_ok=True);args.report.write_text(json.dumps(result,indent=2)+'\n')
    print(json.dumps(result));return 0 if result['status']=='passed' else 1
if __name__=='__main__':raise SystemExit(main())
