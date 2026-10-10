"""Independent exact JSON source, runtime, interpolation and package checks."""
from __future__ import annotations
import argparse
from collections import OrderedDict
from dataclasses import asdict, dataclass
from fractions import Fraction
import hashlib
import json
import os
from pathlib import Path
import random
import sys
import tempfile
from datetime import datetime, timezone

ROOT=next(p for p in Path(__file__).resolve().parents if (p/'Cargo.toml').is_file() and (p/'tools/native_qualification.py').is_file())
sys.path.insert(0,str(ROOT/'tools'))
from native_qualification import run_command


def sha(path):
    h=hashlib.sha256()
    with Path(path).open('rb') as f:
        for chunk in iter(lambda:f.read(1048576),b''):h.update(chunk)
    return h.hexdigest()


def string(value):
    """Encode a Rava String, including scalar escapes outside its short set."""
    result='"'
    for ch in value:
        result += {'"':'\\"','\\':'\\\\','\n':'\\n','\r':'\\r','\t':'\\t'}.get(ch,
            '\\u{'+format(ord(ch),'x')+'}' if ord(ch)<32 else ch)
    return result+'"'


def function(body,result='String'):
    return 'def main() ret '+result+' =\n'+''.join('  '+line+'\n' for line in body.splitlines())


def parse_json(text):
    def pairs(values):
        result=OrderedDict()
        for key,value in values:
            if key in result:raise ValueError('duplicate decoded key')
            result[key]=value
        return result
    value=json.loads(text,parse_int=Fraction,parse_float=Fraction,object_pairs_hook=pairs,
        parse_constant=lambda s:(_ for _ in ()).throw(ValueError(s)))
    def check(value):
        if isinstance(value,str) and any(0xD800<=ord(c)<=0xDFFF for c in value):raise ValueError('isolated surrogate')
        if isinstance(value,dict):
            for k,v in value.items():check(k);check(v)
        if isinstance(value,list):
            for v in value:check(v)
    check(value)
    return value


def shape(value):
    if isinstance(value,dict):return ('object',tuple((k,shape(v)) for k,v in value.items()))
    if isinstance(value,list):return ('array',tuple(shape(v) for v in value))
    if isinstance(value,Fraction):return ('number',value)
    if isinstance(value,bool):return ('bool',value)
    if value is None:return ('null',)
    return ('string',value)


def canonical(value):
    if isinstance(value,dict):return OrderedDict((k,canonical(value[k])) for k in sorted(value))
    if isinstance(value,list):return [canonical(v) for v in value]
    return value


@dataclass(frozen=True)
class Case:
    name: str
    source: str
    expected: str | None=None
    diagnostic: str | None=None
    json_output: bool=False
    token: str | None=None
    token_offset: int | None=None


def literal(name,body,expected=None,canonical_render=False):
    operation='render canonical json' if canonical_render else 'render json'
    source=function('return call '+operation+'(value: json"""'+body+' """)')
    return Case(name,source,body if expected is None else expected,json_output=True)


def external(name,text,expected):
    body='return when call parse json(from: '+string(text)+')\n  is perfect with document then\n    yield call render json(value: document)\n  is imperfect with reason then\n    yield "unexpected parse failure"'
    return Case(name,function(body),expected,json_output=True)


def failure(name,text,issue):
    body='return when call parse json(from: '+string(text)+')\n  is perfect with document then\n    yield "unexpected success"\n  is imperfect with reason then\n    yield when reason\n      is JsonIssue.'+issue+' then\n        yield "'+issue+'"\n      otherwise\n        yield "unexpected issue"'
    return Case(name,function(body),issue)


def cases(generated=24):
    result=[]
    for name,text in [('null','null'),('boolean','true'),('empty_array','[]'),('empty_object','{}'),
        ('nested','{"z":[true,null,{"x":"data"}],"a":false}'),
        ('exact_large','{"n":900719925474099312345678901234567890}'),
        ('exact_decimal','[0.1,0.2,0.30000000000000000000000001]'),
        ('exact_exponents','[1.25e-2,2E3,-4.50e+2,0e99]'),
        ('unicode','{"ação":"😀","end":"é"}'),
        ('scalar_escape','"\\uD83D\\uDE00"'),
        ('control_escapes','["\\b\\f\\n\\r\\t\\u0000","a\\/b"]')]:
        result.append(literal('literal_'+name,text))
    result.extend([
        literal('ordinary_object_order','{"z":1,"a":{"y":2,"b":3}}'),
        literal('canonical_object_order','{"z":1,"a":{"y":2,"b":3}}','{"a":{"b":3,"y":2},"z":1}',True),
        literal('canonical_scalar_key_order','{"𐀀":1,"\ue000":2,"é":3,"a":4}', '{"a":4,"é":3,"\ue000":2,"𐀀":1}',True),
        literal('literal_dollar_escape','{"a":"$$","b":"$${missing}"}','{"a":"$","b":"${missing}"}'),
        external('external_dollars_are_data','{"a":"$$","b":"${missing}"}','{"a":"$$","b":"${missing}"}'),
        external('external_exact','{"n":123456789012345678901234567890.0001}','{"n":123456789012345678901234567890.0001}'),
        external('external_whitespace','\r\n {"x": [ 1, 2 ]}\t','{"x":[1,2]}'),
    ])
    for name,body,expected in [
        ('hole_string','let name be '+string('quote " slash \\ newline\n ${ignored}')+'\nreturn call render json(value: json"""{"value":${name}}""")',json.dumps({'value':'quote " slash \\ newline\n ${ignored}'},ensure_ascii=False)),
        ('hole_int','let n be 9007199254740993123\nreturn call render json(value: json"""${n}""")','9007199254740993123'),
        ('hole_bool','let flag be false\nreturn call render json(value: json"""[${flag}]""")','[false]'),
        ('hole_nested','let child be json"""{"x":1}"""\nreturn call render json(value: json"""[${child},${child}]""")','[{"x":1},{"x":1}]'),
        ('hole_finite_decimal','return when call finite decimal(value: 0.1 + 0.2)\n  is perfect with n then\n    yield call render json(value: json"""{"n":${n}}""")\n  is imperfect with reason then\n    yield "unexpected numeric failure"','{"n":0.3}'),
        ('captured_local','let name be "captured"\nlet make be function() ret Json =\n  return json"""{"name":${name}}"""\nreturn call render json(value: call make())','{"name":"captured"}'),
        ('captured_json','let child be json"""{"x":42}"""\nlet make be function() ret Json =\n  return json"""[${child}]"""\nreturn call render json(value: call make())','[{"x":42}]'),
        ('generic_ordinary_use','let child be call identity(value: json"""{"x":42}""")\nreturn call render json(value: child)','{"x":42}'),
    ]:
        prefix='def identity with any T(value of T) ret T =\n  return value\n\n' if name=='generic_ordinary_use' else ''
        result.append(Case(name,prefix+function(body),expected,json_output=True))
    result.append(Case('constant_dependency','let name be "constant"\nlet document be json"""{"name":${name}}"""\n'+function('return call render json(value: document)'),'{"name":"constant"}',json_output=True))
    result.append(Case('constant_local_shadow','let name be "outer"\n'+function('let name be "local"\nreturn call render json(value: json"""{"name":${name}}""")'),'{"name":"local"}',json_output=True))
    for name,body in [('unordered_object_equality','json"""{"a":1,"b":2}""" is json"""{"b":2,"a":1}"""'),
        ('array_order_inequality','json"""[1,2]""" is not json"""[2,1]"""'),
        ('exact_numeric_equality','json"""1e2""" is json"""100.000"""')]:
        result.append(Case(name,function('return '+body,'Bool'),'true'))
    for name,value,issue in [
        ('empty','','MalformedSyntax'),('trailing','{} []','MalformedSyntax'),('comment','/* hi */ {}','MalformedSyntax'),
        ('leading_zero','01','MalformedSyntax'),('plus','+1','MalformedSyntax'),('trailing_comma','[1,]','MalformedSyntax'),
        ('bad_number','1.','MalformedSyntax'),('nan','NaN','MalformedSyntax'),('infinity','Infinity','MalformedSyntax'),
        ('bad_escape','"\\x41"','MalformedSyntax'),('lone_high','"\\uD800"','MalformedSyntax'),
        ('lone_low','"\\uDC00"','MalformedSyntax'),('actual_control','"a\nb"','MalformedSyntax'),
        ('duplicate','{"a":1,"a":2}','DuplicateKey'),('escaped_duplicate','{"a":1,"\\u0061":2}','DuplicateKey'),
        ('nested_duplicate','{"x":{"a":1,"a":2}}','DuplicateKey')]:
        result.append(failure('parse_'+name,value,issue))
    for name,body in [('trailing_comma','[1,]'),('key_hole','{${name}:1}'),('quoted_hole','{"x":"${name}"}'),
        ('fragment_hole','{"x":"hello ${name}"}'),('expression_hole','${name + 1}'),('qualified_hole','${name.value}'),
        ('duplicate_key','{"a":1,"\\u0061":2}'),('unpaired_surrogate','"\\uD800"')]:
        result.append(Case('invalid_literal_'+name,function('let name be 1\nreturn call render json(value: json"""'+body+' """)'),diagnostic='E_FORMAT'))
    for name,ty in [('number','Number'),('text','Text'),('list','List of Int'),('option','Option of Int'),('grant','FileRead')]:
        source='def bad(value of '+ty+') ret Json =\n  return json"""{"x":${value}}"""\n\n'+function('return "unused"')
        result.append(Case('invalid_hole_'+name,source,diagnostic='E_TYPE'))
    result.append(Case('undefined_hole',function('return call render json(value: json"""${missing}""")'),diagnostic='E_SCOPE',token='missing'))
    result.append(Case('json_has_no_order',function('return json"""1""" < json"""2"""','Bool'),diagnostic='E_TYPE'))
    result.append(Case('source_nesting_bound',function('return call render json(value: json"""'+'['*129+'0'+']'*129+'""")'),diagnostic='E_LIMIT'))
    for ending in ['\n','\r\n','\r']:
        source='def bad(value of Number) ret Json =\n  # ação 😀\n  return json"""{"x":${value}}"""\n'
        source=source.replace('\n',ending)
        offset=source.encode().rindex(b'value')
        result.append(Case('original_span_'+repr(ending),source,diagnostic='E_TYPE',token='value',token_offset=offset))
    for operation,name in [('render json','ordinary'),('render canonical json','canonical')]:
        body='let first be when call parse json(from: "1e4096")\n  is perfect with document then\n    yield document\n  is imperfect with reason then\n    return false\n'
        body+='let encoded be call '+operation+'(value: first)\nreturn when call parse json(from: encoded)\n  is perfect with second then\n    yield first is second\n  is imperfect with reason then\n    yield false'
        result.append(Case('exponent_boundary_roundtrip_'+name,function(body,'Bool'),'true'))
    for name,body,expected in [
        ('negative_zero','[-0,-0.0,0e20]','[0,0,0]'),
        ('integral_exponent','1.200e3','1200'),
        ('fraction_exponent','1.200e-3','0.0012'),
        ('trailing_zeroes','[1.23000,-4.5000,0.00010]','[1.23,-4.5,0.0001]'),
        ('compact_structure',' { "z" : [ 1, 2 ], "a" : true } ','{"z":[1,2],"a":true}'),
        ('decoded_dollar','{"value":"\\u0024{missing}"}','{"value":"${missing}"}'),
    ]:
        result.append(Case('exact_render_'+name,function('return call render json(value: json"""'+body+' """)'),expected))
    rng=random.Random(20260920)
    for index in range(generated):
        integer=rng.randrange(-10**45,10**45);places=rng.randrange(0,28)
        digits=str(abs(integer)).rjust(places+1,'0')
        encoded=(('-' if integer<0 else '')+digits[:-places]+'.'+digits[-places:]) if places else str(integer)
        body='{"z":'+encoded+',"a":['+str(index)+',true,null]}'
        expected='{"a":['+str(index)+',true,null],"z":'+encoded+'}'
        result.append(literal('generated_exact_'+str(index),body,expected,True))
    assert len({case.name for case in result})==len(result)
    return result


def package_cases():
    manifest='[project]\nname="json-review"\nlanguage="0.0.1"\nunicode="16.0.0"\nmarkdown="commonmark-0.31.2-safe"\n[grants]\n[modules]\n"Document"="document.rava"\n"Application"="application.rava"\n'
    doc='domain Document\nlet label be "module"\npublic def build(value of Int) ret Json =\n  return json"""{"label":${label},"value":${value}}"""\n'
    app='domain Application\nimport Document as D\ndef main() ret String =\n  return call render json(value: call D.build(value: 42))\n'
    yield ('package_hole_resolution',{'rava.toml':manifest,'document.rava':doc,'application.rava':app},'{"label":"module","value":42}')
    doc='domain Document\npublic def build(value of String) ret Function() ret (Json) requires [] =\n  let make be function() ret Json =\n    return json"""{"value":${value}}"""\n  return make\n'
    app='domain Application\nimport Document as D\ndef main() ret String =\n  let make be call D.build(value: "capture")\n  return call render json(value: call make())\n'
    yield ('package_captured_hole',{'rava.toml':manifest,'document.rava':doc,'application.rava':app},'{"value":"capture"}')


def output_problem(observed,case):
    if case.json_output:
        try:
            if shape(parse_json(observed))!=shape(parse_json(case.expected)):return 'JSON value/order differs from exact expected structure'
        except (ValueError,TypeError) as error:return 'invalid JSON result: '+str(error)
    elif observed!=case.expected+'\n':return 'output differs: '+repr(observed)+' expected '+repr(case.expected+'\n')
    return ''


def main(arguments=None, *, source_cases=cases, packages=package_cases, package_json_output=True, scope="M06-01a independent JSON source and package execution"):
    ap=argparse.ArgumentParser(description=__doc__);ap.add_argument('--compiler',type=Path);ap.add_argument('--runtime',type=Path)
    ap.add_argument('--report',type=Path,required=True);ap.add_argument('--generated',type=int,default=24)
    ap.add_argument('--prepare',action='store_true');ap.add_argument('--native',action='store_true');ap.add_argument('--case',default='')
    args=ap.parse_args(arguments);corpus=[x for x in source_cases(args.generated) if args.case in x.name];package_fixtures=list(packages())
    if args.prepare:
        args.report.write_text(json.dumps({'source_cases':[asdict(x) for x in corpus], 'packages':[{'name':n,'files':f,'expected':e} for n,f,e in package_fixtures]},indent=2,ensure_ascii=False)+'\n');print('Prepared',len(corpus),'source cases');return 0
    if not args.compiler or not args.runtime:ap.error('compiler and runtime required')
    compiler=args.compiler.resolve();runtime=args.runtime.resolve();identity={'compiler':sha(compiler),'runtime':sha(runtime)}
    env={k:v for k,v in os.environ.items() if not k.startswith('RAVA_')};env['RAVA_RUNTIME_LIB']=str(runtime)
    record={'started_at':datetime.now(timezone.utc).isoformat(),'scope':scope,'artifacts':identity,'harness_sha256':sha(Path(__file__)),'results':[],'status':'running'}
    args.report.parent.mkdir(parents=True,exist_ok=True)
    def save():
        tmp=args.report.with_suffix('.tmp');tmp.write_text(json.dumps(record,indent=2,ensure_ascii=False)+'\n');tmp.replace(args.report)
    def verify_pair():
        if sha(compiler)!=identity['compiler'] or sha(runtime)!=identity['runtime']:raise RuntimeError('artifact pair changed')
    def invoke(cmd,cwd):return run_command([compiler,*cmd],cwd=cwd,environment=env,timeout=60)
    def check_case(case,files=None):
        verify_pair();steps=[];problem=''
        with tempfile.TemporaryDirectory(prefix='rava-m06-json-review-') as directory:
            root=Path(directory)
            if files:
                for name,content in files.items():(root/name).write_text(content)
                source_args=['--manifest',root/'rava.toml']
            else:
                (root/'input.rava').write_bytes(case.source.encode());source_args=[root/'input.rava']
            checked=invoke(['check',*source_args,'--json'],root);steps.append(asdict(checked))
            try:
                data=json.loads(checked.stdout or checked.stderr)
                if not checked.completed:problem='check did not complete'
                elif case.diagnostic:
                    if checked.returncode!=1 or data.get('success') is not False:problem='expected rejecting check'
                    else:
                        selected=[d for d in data.get('diagnostics',[]) if d.get('code')==case.diagnostic]
                        if not selected:problem='expected diagnostic '+case.diagnostic
                        elif case.token:
                            labels=[label for d in selected for label in d['labels'] if label.get('primary')]
                            raw=case.source.encode();want=case.token.encode()
                            if not any(raw[x['start']:x['end']]==want for x in labels):problem='diagnostic does not select original token'
                            if case.token_offset is not None and not any(x['start']==case.token_offset for x in labels):problem='diagnostic offset differs from original bytes'
                elif checked.returncode!=0 or data.get('success') is not True:problem='expected accepting check'
            except (ValueError,KeyError,TypeError) as error:problem='invalid diagnostic JSON: '+str(error)
            if not problem and not case.diagnostic:
                ref=invoke(['reference',*source_args,'--json'],root);steps.append(asdict(ref))
                try:
                    data=json.loads(ref.stdout)
                    if not ref.completed or ref.returncode!=0 or data.get('success') is not True:problem='reference execution failed'
                    else:problem=output_problem(data['output'],case)
                except (ValueError,TypeError,KeyError) as error:problem='reference result: '+str(error)
                if not problem and args.native:
                    exe=root/'application';built=invoke(['build',*source_args,'-o',exe],root);steps.append(asdict(built))
                    if not built.completed or built.returncode!=0:problem='native build failed'
                    else:
                        with exe.open('rb') as stream:header=stream.read(4)
                        if header not in [b'\x7fELF',bytes.fromhex('cffaedfe')]:problem='unrecognized native executable'
                        child=root/'relocated';child.mkdir();moved=child/'application';exe.rename(moved)
                        native_env={k:v for k,v in env.items() if not k.startswith('RAVA_')};native_env['PATH']='/usr/bin:/bin'
                        out=run_command([moved],cwd=child,environment=native_env,timeout=60);steps.append(asdict(out))
                        if not out.completed or out.returncode!=0 or out.stderr:problem='native execution failed'
                        elif not problem:problem=output_problem(out.stdout,case)
                        moved.unlink()
            originals=files or {'input.rava':case.source}
            for name,content in originals.items():
                if (root/name).read_bytes()!=content.encode():problem='source fixture changed'
        verify_pair()
        row={'name':case.name,'status':'failed' if problem else 'passed','detail':problem,'source':case.source,'source_sha256':hashlib.sha256(case.source.encode()).hexdigest(),'expected':case.expected,'diagnostic':case.diagnostic,'processes':steps}
        if files:row['files']=files
        record['results'].append(row);save();print(row['status'],case.name,problem,flush=True)
    save()
    for case in corpus:check_case(case)
    if not args.case:
        for name,files,expected in package_fixtures:check_case(Case(name,files['application.rava'],expected,json_output=package_json_output),files)
    failures=sum(x['status']=='failed' for x in record['results']);record.update(status='passed' if not failures else 'failed',finished_at=datetime.now(timezone.utc).isoformat(),counts={'passed':len(record['results'])-failures,'failed':failures,'skipped':0},source_cases=len(corpus),package_cases=len(package_fixtures) if not args.case else 0);save();print(record['counts']);return int(bool(failures))
if __name__=='__main__':raise SystemExit(main())
