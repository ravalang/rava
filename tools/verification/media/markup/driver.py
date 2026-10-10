"""Fixed-pair source acceptance with exact output and independent HTML-tree checks."""
from __future__ import annotations
from dataclasses import dataclass,field,asdict
from datetime import datetime,timezone
from html.parser import HTMLParser
from pathlib import Path
import argparse,hashlib,json,os,sys,tempfile
ROOT=next(p for p in Path(__file__).resolve().parents if (p/'tools/native_qualification.py').is_file())
sys.path.insert(0,str(ROOT/'tools'))
from native_qualification import run_command

VOID={'area','base','br','col','embed','hr','img','input','link','meta','param','source','track','wbr'}
class TreeParser(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True);self.tree=[];self.stack=[self.tree];self.tags=[]
    def handle_starttag(self,tag,attrs):
        node=['element',tag,sorted(attrs),[]];self.stack[-1].append(node)
        if tag not in VOID:self.tags.append(tag);self.stack.append(node[3])
    def handle_startendtag(self,tag,attrs):
        self.handle_starttag(tag,attrs)
        if tag not in VOID:self.handle_endtag(tag)
    def handle_endtag(self,tag):
        if not self.tags or self.tags[-1]!=tag:raise ValueError('mismatched output closing tag '+tag)
        self.tags.pop();self.stack.pop()
    def handle_data(self,data):
        nodes=self.stack[-1]
        if nodes and nodes[-1][0]=='text':nodes[-1][1]+=data
        else:nodes.append(['text',data])
    def handle_comment(self,text):self.stack[-1].append(['comment',text])
    def handle_decl(self,text):self.stack[-1].append(['declaration',text])
    def unknown_decl(self,text):raise ValueError('unsupported declaration '+text)

def html_tree(value):
    p=TreeParser();p.feed(value);p.close()
    if p.tags:raise ValueError('unclosed output element')
    return p.tree

def string(value):
    out='"'
    for c in value:
        out += {'"':'\\"','\\':'\\\\','\n':'\\n','\r':'\\r','\t':'\\t'}.get(c,'\\u{'+format(ord(c),'x')+'}' if ord(c)<32 else c)
    return out+'"'

def function(body,returns='String'):
    # Keep document-literal body bytes intact while indenting surrounding Rava.
    lines=[];in_literal=False
    for line in body.splitlines():
        lines.append(('' if in_literal else '  ')+line+'\n')
        if line.count('"""') % 2:in_literal=not in_literal
    return 'def main() ret '+returns+' =\n'+''.join(lines)

def sha(path):
    h=hashlib.sha256()
    with Path(path).open('rb') as f:
        for part in iter(lambda:f.read(1048576),b''):h.update(part)
    return h.hexdigest()

@dataclass(frozen=True)
class Case:
    name:str
    source:str
    expected:str|None=None
    diagnostic:str|None=None
    token:str|None=None
    token_offset:int|None=None
    rule:str|None=None
    mode:str='exact'
    files:dict[str,str]=field(default_factory=dict)
    environment:dict[str,str]=field(default_factory=dict)
    launch_args:tuple[str,...]=()

def markdown_tree(value):
    def clean(nodes,container='root'):
        elements=any(n[0]=='element' and (container!='li' or n[1] in {'p','pre','blockquote','ul','ol','h1','h2','h3','h4','h5','h6','hr'}) for n in nodes)
        out=[]
        for node in nodes:
            if node[0]=='text' and not node[1].strip() and elements and container in ['root','blockquote','ul','ol','li']:
                continue
            if node[0]=='element':node=[node[0],node[1],node[2],clean(node[3],node[1])]
            out.append(node)
        return out
    return clean(html_tree(value))

def output_problem(output,case):
    if not output.endswith('\n'):return 'missing terminal newline'
    rendered=output[:-1]
    if case.mode=='markdown-html':
        try:
            if markdown_tree(rendered)!=markdown_tree(case.expected):return 'rendered Markdown HTML structure/content differs'
        except ValueError as e:return 'invalid rendered Markdown HTML: '+str(e)
    elif case.mode=='html':
        try:
            if html_tree(rendered)!=html_tree(case.expected):return 'rendered HTML tree differs'
        except ValueError as e:return 'invalid rendered HTML: '+str(e)
    elif case.mode=='json':
        try:
            if json.loads(output)!=json.loads(case.expected):return 'serialized document differs'
        except ValueError as e:return 'invalid document JSON: '+str(e)
    elif output!=case.expected+'\n':return 'exact output differs'
    return ''

def main(cases,argv=None):
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument('--compiler',type=Path);ap.add_argument('--runtime',type=Path)
    ap.add_argument('--report',type=Path,required=True);ap.add_argument('--native',action='store_true');ap.add_argument('--prepare',action='store_true');ap.add_argument('--case',default='')
    args=ap.parse_args(argv);rows=[c for c in cases if args.case in c.name]
    if not rows:ap.error('no matching cases')
    args.report.parent.mkdir(parents=True,exist_ok=True)
    if args.prepare:args.report.write_text(json.dumps([asdict(c) for c in rows],ensure_ascii=False,indent=2)+'\n');print('Prepared',len(rows),'source cases');return 0
    if not args.compiler or not args.runtime:ap.error('compiler and runtime required')
    compiler=args.compiler.resolve();runtime=args.runtime.resolve();identity={'compiler':sha(compiler),'runtime':sha(runtime)}
    baseenv={k:v for k,v in os.environ.items() if not k.startswith('RAVA_')};baseenv['RAVA_RUNTIME_LIB']=str(runtime)
    harness_files={p.name:sha(p) for p in sorted(Path(__file__).parent.glob('*.py'))}
    result={'scope':'M06-02 independent markup source, native/reference and module acceptance','started_at':datetime.now(timezone.utc).isoformat(),'status':'running','artifacts':identity,'harness_sha256':sha(__file__),'harness_files':harness_files,'results':[]}
    def save():
        p=args.report.with_suffix('.tmp');p.write_text(json.dumps(result,indent=2,ensure_ascii=False)+'\n');p.replace(args.report)
    save()
    for c in rows:
        error='';steps=[];env={**baseenv,**c.environment}
        with tempfile.TemporaryDirectory(prefix='rava-markup-review-') as name:
            root=Path(name);files=c.files or {'input.rava':c.source}
            for file,content in files.items():p=root/file;p.parent.mkdir(parents=True,exist_ok=True);p.write_bytes(content.encode())
            sourceargs=['--manifest',root/'rava.toml'] if c.files else [root/'input.rava']
            def invoke(arguments):
                p=run_command([compiler,*arguments],cwd=root,environment=env,timeout=60);steps.append(asdict(p));return p
            checked=invoke(['check',*sourceargs,'--json'])
            try:
                d=json.loads(checked.stdout if checked.returncode==0 else checked.stderr)
                if not checked.completed:error='checking did not complete'
                elif c.diagnostic:
                    if checked.returncode!=1 or d.get('success') is not False:error='expected rejecting check'
                    else:
                        selected=[x for x in d.get('diagnostics',[]) if x.get('code')==c.diagnostic and (c.rule is None or x.get('rule')==c.rule)]
                        if not selected:error='expected diagnostic '+c.diagnostic
                        elif c.token:
                            labels=[l for x in selected for l in x.get('labels',[]) if l.get('primary')]
                            source=c.source.encode();want=c.token.encode()
                            if not any(source[l['start']:l['end']]==want and (c.token_offset is None or l['start']==c.token_offset) for l in labels):error='original token/span differs'
                elif checked.returncode!=0 or d.get('success') is not True:error='expected accepting check'
            except (ValueError,TypeError,KeyError) as e:error='invalid checking response: '+str(e)
            if not error and not c.diagnostic:
                p=invoke(['reference',*sourceargs,*c.launch_args,'--json'])
                try:
                    d=json.loads(p.stdout)
                    if not p.completed or p.returncode or d.get('success') is not True:error='reference execution failed'
                    else:error=output_problem(d['output'],c)
                except (ValueError,TypeError,KeyError) as e:error='invalid reference response: '+str(e)
                if not error and args.native:
                    exe=root/'program';p=invoke(['build',*sourceargs,'-o',exe])
                    if not p.completed or p.returncode:error='native build failed'
                    else:
                        with exe.open('rb') as f:header=f.read(4)
                        if header not in [bytes.fromhex('cffaedfe'),b'\x7fELF']:error='invalid native artifact'
                        relocated=root/'relocated';relocated.mkdir();moved=relocated/'program';exe.rename(moved)
                        nenv={k:v for k,v in env.items() if not k.startswith('RAVA_')};nenv.update(c.environment);nenv['PATH']='/usr/bin:/bin'
                        nativeargs=(['--manifest',str(root/'rava.toml')] if c.files and c.launch_args else [])+list(c.launch_args)
                        p=run_command([moved,*nativeargs],cwd=relocated,environment=nenv,timeout=60);steps.append(asdict(p))
                        if not p.completed or p.returncode or p.stderr:error='native execution failed'
                        elif not error:error=output_problem(p.stdout,c)
                        moved.unlink()
            for file,content in files.items():
                if (root/file).read_bytes()!=content.encode():error='source fixture was changed'
        result['results'].append({**asdict(c),'status':'failed' if error else 'passed','detail':error,'processes':steps});save();print(result['results'][-1]['status'],c.name,error,flush=True)
    if identity!={'compiler':sha(compiler),'runtime':sha(runtime)}:raise RuntimeError('compiler/runtime changed')
    for name,digest in harness_files.items():
        if sha(Path(__file__).parent/name)!=digest:raise RuntimeError('acceptance source changed during run: '+name)
    failures=sum(x['status']=='failed' for x in result['results']);result.update(status='failed' if failures else 'passed',finished_at=datetime.now(timezone.utc).isoformat(),counts={'passed':len(rows)-failures,'failed':failures,'skipped':0});save();print(result['counts']);return int(bool(failures))
