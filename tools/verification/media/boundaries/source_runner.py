"""Text compatibility and immutable-value checks across native/reference execution."""
from __future__ import annotations
import argparse
from dataclasses import asdict
from datetime import datetime, timezone
import hashlib,json,os
from pathlib import Path
import sys,tempfile
ROOT=next(p for p in Path(__file__).resolve().parents if (p/'tools/native_qualification.py').is_file())
sys.path.insert(0,str(ROOT/'tools'))
from native_qualification import run_command

def digest(path):
    h=hashlib.sha256()
    with Path(path).open('rb') as f:
        for block in iter(lambda:f.read(1024*1024),b''):h.update(block)
    return h.hexdigest()

def function(body,result='String'):
    return 'def main() ret '+result+' =\n'+''.join('  '+line+'\n' for line in body.splitlines())

def rava_string(value):
    out='"'
    for c in value:
        out += {'"':'\\"','\\':'\\\\','\n':'\\n','\r':'\\r','\t':'\\t'}.get(c,'\\u{'+format(ord(c),'x')+'}' if ord(c)<32 else c)
    return out+'"'

def cases():
    rows=[]
    def good(name,source,expected):rows.append({'name':name,'source':source,'expected':expected+'\n'})
    def bad(name,source,diagnostic='E_TYPE'):rows.append({'name':name,'source':source,'diagnostic':diagnostic})
    for name,value in [('empty',''),('scalar_text','ação 😀 e\u0301'),('line_breaks','first\n\nsecond\r\nthird'),('controls','\t\x00\b'),('literal_markup','<script>alert(1)</script> ${binding} $$')]:
        good(name,function('return call plain text(from: text'+rava_string(value)+')'),value)
    good('generic_Text','def identity with any T(value of T) ret T =\n  return value\n\n'+function('let content be call identity(value: text"generic")\nreturn call plain text(from: content)'), 'generic')
    good('captured_Text',function('let content be text"captured"\nlet read be function() ret String =\n  return call plain text(from: content)\nreturn call read()'),'captured')
    good('Text_in_record','type Message has\n  content of Text\n\n'+function('let message be Message { content: text"record" }\nreturn call plain text(from: message.content)'),'record')
    good('Text_in_list',function('let texts be [text"first", text"second"]\nreturn when texts\n  is empty then\n    yield "missing"\n  has first as head and rest as tail then\n    yield call plain text(from: head)'), 'first')
    good('pipeline_Text',function('return take text"pipeline"\n  then call plain text(from: it)\n  yield it'),'pipeline')
    good('loop_outer_Text_survives',function('let content be text"retained"\nlet result be repeat with state be 0\n  when state\n    is 1000 then\n      finish with content\n    otherwise\n      next with state + 1\nreturn call plain text(from: result)'),'retained')
    good('Text_value_equality',function('return text"same" is text"same"','Bool'),'true')
    good('scalar_identity_preserved',function('return text"é" is text"e\\u{301}"','Bool'),'false')
    good('Text_rule','rule ready for Text =\n  (call plain text(from: it)) is "ready"\n\n'+function('return text"ready" satisfies ready','Bool'),'true')
    bad('Text_String_distinct',function('return text"value"'))
    bad('raw_Text_construction',function('let content be Text { content: "value" }\nreturn call plain text(from: content)'))
    bad('private_Text_projection',function('let content be text"value"\nreturn content.content'))
    bad('Text_JSON_needs_encoder',function('let content be text"value"\nreturn call render json(value: json"""${content}""")'))
    return rows

def main(argv=None):
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--compiler',type=Path,required=True);p.add_argument('--runtime',type=Path,required=True);p.add_argument('--report',type=Path,required=True)
    p.add_argument('--fixtures',type=Path,required=True);p.add_argument('--native',action='store_true')
    a=p.parse_args(argv);compiler=a.compiler.resolve();runtime=a.runtime.resolve()
    corpus=json.loads(a.fixtures.read_text()) if a.fixtures else cases()
    identity={'compiler':digest(compiler),'runtime':digest(runtime)}
    env={k:v for k,v in os.environ.items() if not k.startswith('RAVA_')};env['RAVA_RUNTIME_LIB']=str(runtime)
    result={'scope':'M06-02 markup boundaries; exact expected results, diagnostics, source preservation and relocated native binaries','started_at':datetime.now(timezone.utc).isoformat(),'artifacts':identity,'harness_sha256':digest(__file__),'results':[]}
    for row in corpus:
        steps=[];error=''
        with tempfile.TemporaryDirectory(prefix='rava-text-review-') as tmp:
            root=Path(tmp);source=root/'main.rava';source.write_bytes(row['source'].encode())
            def command(args):
                out=run_command([compiler,*args],cwd=root,environment=env,timeout=60)
                steps.append(asdict(out));return out
            checked=command(['check',source,'--json'])
            if not checked.completed:error='checking did not complete'
            else:
                try:
                    report=json.loads(checked.stdout if checked.returncode == 0 else checked.stderr)
                    if 'diagnostic' in row:
                        if checked.returncode!=1 or report.get('success') is not False or row['diagnostic'] not in [d.get('code') for d in report.get('diagnostics',[])]:error='expected '+row['diagnostic']
                    elif checked.returncode!=0 or report.get('success') is not True:error='valid source rejected'
                except (ValueError,TypeError):error='invalid check JSON'
            if not error and 'diagnostic' not in row:
                reference=command(['reference',source])
                if not reference.completed or reference.returncode or reference.stderr or reference.stdout!=row['expected']:error='reference output differs'
                if not error and a.native:
                    binary=root/'app';built=command(['build',source,'-o',binary])
                    if not built.completed or built.returncode:error='native build failed'
                    else:
                        with binary.open('rb') as f:header=f.read(4)
                        if header not in [b'\x7fELF',bytes.fromhex('cffaedfe')]:error='invalid native header'
                        directory=root/'relocated';directory.mkdir();moved=directory/'app';binary.rename(moved)
                        clean_env={k:v for k,v in env.items() if not k.startswith('RAVA_')};clean_env['PATH']='/usr/bin:/bin'
                        native=run_command([moved],cwd=directory,environment=clean_env,timeout=60);steps.append(asdict(native))
                        if not native.completed or native.returncode or native.stderr or native.stdout!=row['expected']:error='native output differs'
                        moved.unlink()
            if source.read_bytes()!=row['source'].encode():error='source was changed'
        result['results'].append({**row,'status':'failed' if error else 'passed','error':error,'processes':steps})
        print(('FAIL' if error else 'PASS'),row['name'],error,flush=True)
    if identity!={'compiler':digest(compiler),'runtime':digest(runtime)}:raise RuntimeError('compiler/runtime pair changed')
    failures=sum(row['status']=='failed' for row in result['results']);result.update(status='failed' if failures else 'passed',counts={'passed':len(corpus)-failures,'failed':failures,'skipped':0},finished_at=datetime.now(timezone.utc).isoformat())
    a.report.parent.mkdir(parents=True,exist_ok=True);a.report.write_text(json.dumps(result,indent=2,ensure_ascii=False)+'\n');print(result['counts']);return int(bool(failures))
if __name__=='__main__':raise SystemExit(main())
