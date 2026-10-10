"""Independent package-origin and namespace probes over source files."""
from __future__ import annotations
import argparse
from dataclasses import dataclass
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import tempfile
from typing import Dict, Optional
from native_qualification import run_command

@dataclass(frozen=True)
class Case:
    name: str
    sources: Dict[str,str]
    output: Optional[str] = None
    diagnostic: Optional[str] = None


def manifest(sources: Dict[str,str]) -> str:
    text = '[project]\nname="origin-review"\nlanguage="0.0.1"\nunicode="16.0.0"\nmarkdown="commonmark-0.31.2-safe"\n[grants]\n[modules]\n'
    return text + ''.join(json.dumps(name)+'='+json.dumps(name+'.rava')+'\n' for name in sources)


def cases():
    model='domain Models\ntype Hidden has\n  amount of Int\npublic def item() ret Hidden =\n  return Hidden { amount: 42 }\n'
    yield Case('public_function_preserves_private_nominal_payload',{'Models':model,'Application':'domain Application\nimport Models as M\ndef main() ret Int =\n  return (call M.item()).amount\n'},'42\n')
    yield Case('private_nominal_still_requires_export',{'Models':model,'Application':'domain Application\nimport Models as M\ndef main() ret Int =\n  let value be M.Hidden { amount: 1 }\n  return value.amount\n'},diagnostic='E_PRIVATE')
    yield Case('qualified_core_operation_preserves_builtin',{'Application':'domain Application\ndef main() ret Number =\n  return call Core.as number(value: 42)\n'},'42\n')
    yield Case('generic_function_result_shares_one_constant_type',{'Application':'domain Application\ndef same with any T(value of T) ret T =\n  return value\nlet answer be call same(value: 42)\ndef main() ret Bool =\n  return answer\n'},diagnostic='E_TYPE')
    yield Case('closure_preserves_module_constant',{'Models':'domain Models\nlet amount be 41\npublic def make() ret Function (value of Int) ret (Int) requires [] =\n  return function (value of Int) ret Int =\n    return amount + value\n','Application':'domain Application\nimport Models as M\ndef main() ret Int =\n  let add be call M.make()\n  return call add(value: 1)\n'},'42\n')
    yield Case('closure_parameter_shadows_module_constant',{'Models':'domain Models\nlet value be 99\npublic def make() ret Function (value of Int) ret (Int) requires [] =\n  return function (value of Int) ret Int =\n    return value + 1\n','Application':'domain Application\nimport Models as M\ndef main() ret Int =\n  let add be call M.make()\n  return call add(value: 41)\n'},'42\n')
    yield Case('separate_nested_domains_keep_same_spelled_cases',{'Models':'domain Models\npublic type Choice is either\n  Empty\npublic def value() ret Choice =\n  return Empty\n','Models.Detail':'domain Models.Detail\npublic type Choice is either\n  Empty\npublic def value() ret Choice =\n  return Empty\n','Application':'domain Application\nimport Models as A\nimport Models.Detail as B\ndef main() ret Bool =\n  return call A.value() is call B.value()\n'},diagnostic='E_TYPE')
    yield Case('qualified_generic_types_preserve_import_owner',{'Models':'domain Models\npublic type Box with any T has\n  value of T\npublic def box with any T(value of T) ret Box of (T) =\n  return Box { value: value }\n','Application':'domain Application\nimport Models as M\ndef read(value of M.Box of (Int)) ret Int =\n  return value.value\ndef main() ret Int =\n  return call read(value: call M.box(value: 42))\n'},'42\n')
    yield Case('explicit_prelude_namespace_rejects_unknown_primitive',{'Application':'domain Application\ndef main() ret Int =\n  return call Core.unknown(value: 42)\n'},diagnostic='E_SCOPE')
    for newline,label in [('\n','lf'),('\r\n','crlf'),('\r','cr')]:
        model='domain Models\n# café 😀\npublic def answer() ret Int =\n  return true\n'.replace('\n',newline)
        yield Case('imported_diagnostic_'+label,{'Models':model,'Application':'domain Application\nimport Models as M\ndef main() ret Int =\n  let value be call M.answer()\n  return value + 0\n'},diagnostic='E_TYPE')


def execute(compiler: Path, report: Path):
    results=[]
    def record(name,success,detail,source=None):
        item={'name':name,'passed':bool(success),'detail':detail}
        if source is not None:item['source_hashes']={k:hashlib.sha256(v.encode()).hexdigest() for k,v in source.items()}
        results.append(item)
        print(name,'PASS' if success else 'FAIL',flush=True)
    for case in cases():
        with tempfile.TemporaryDirectory(prefix='rava-origin-') as folder:
            root=Path(folder).resolve();mp=root/'rava.toml';mp.write_text(manifest(case.sources))
            for name,source in case.sources.items():(root/(name+'.rava')).write_bytes(source.encode())
            checked=run_command([compiler,'check','--manifest',mp,'--json'],cwd=root,timeout=10)
            payload=checked.stdout if checked.returncode==0 else checked.stderr
            try:data=json.loads(payload)
            except ValueError:data={}
            success=checked.returncode==(1 if case.diagnostic else 0) and data.get('success')==(case.diagnostic is None)
            details={'exit':checked.returncode,'stdout':checked.stdout,'stderr':checked.stderr}
            if case.diagnostic:
                ds=data.get('diagnostics',[]);success=success and any(d.get('code')==case.diagnostic for d in ds)
                if case.name.startswith('imported_diagnostic_'):
                    d=next((d for d in ds if d.get('code')==case.diagnostic),{})
                    original=case.sources['Models'].encode();start=original.rfind(b'true')
                    success=success and d.get('source')==str(root/'Models.rava') and any(l.get('start')==start and l.get('end')==start+4 for l in d.get('labels',[]))
            elif success:
                process=run_command([compiler,'reference','--manifest',mp,'--json'],cwd=root,timeout=10)
                try:reference=json.loads(process.stdout)
                except ValueError:reference={}
                success=process.returncode==0 and reference.get('output')==case.output
                details['reference_exit']=process.returncode;details['reference_output']=reference.get('output');details['reference_error']=process.stderr
            record(case.name,success,details,case.sources)
    with tempfile.TemporaryDirectory(prefix='rava-explain-origins-') as folder:
        root=Path(folder).resolve()
        sources={
          'Models':'domain Models\n# café 😀\nlet base be 40\npublic def answer() ret Int =\n  return base + 2\n',
          'Application':'domain Application\nimport Models as M\ndef main() ret Int =\n  let value be call M.answer()\n  return value + 0\n'}
        mp=root/'rava.toml';mp.write_text(manifest(sources))
        for name,source in sources.items():(root/(name+'.rava')).write_bytes(source.encode())
        proc=run_command([compiler,'explain','--manifest',mp,'--json'],cwd=root,timeout=10)
        try:d=json.loads(proc.stdout)
        except ValueError:d={}
        spans=[];valid=proc.returncode==0 and d.get('verified') is True
        for function in d.get('functions',[]):
            for block in function.get('blocks',[]):
                for item in block.get('instructions',[]):
                    source=item.get('source');start=item.get('source_start');end=item.get('source_end')
                    target=Path(source) if isinstance(source,str) else None
                    if target and target.parent==root and target.name in [n+'.rava' for n in sources]:
                        original=target.read_bytes()
                        good=isinstance(start,int) and isinstance(end,int) and 0<=start<=end<=len(original)
                        if good:
                            try:original[:start].decode();original[:end].decode()
                            except UnicodeDecodeError:good=False
                        valid=valid and good;spans.append({'source':target.name,'start':start,'end':end,'valid':good})
                    else:valid=False
        record('explanation_preserves_original_unicode_file_ranges',valid and len(spans)>0 and len({s['source'] for s in spans})==2,{'origins':spans,'stderr':proc.stderr},sources)
    output={'date':datetime.now(timezone.utc).isoformat(),'compiler':str(compiler),'compiler_sha256':hashlib.sha256(compiler.read_bytes()).hexdigest(),'checks':len(results),'passed':sum(r['passed'] for r in results),'results':results,'success':all(r['passed'] for r in results)}
    report.parent.mkdir(parents=True,exist_ok=True);report.write_text(json.dumps(output,indent=2,ensure_ascii=False)+'\n')
    return 0 if output['success'] else 1

if __name__=='__main__':
    parser=argparse.ArgumentParser();parser.add_argument('--compiler',type=Path,required=True);parser.add_argument('--report',type=Path,required=True);args=parser.parse_args()
    raise SystemExit(execute(args.compiler.resolve(),args.report.resolve()))
