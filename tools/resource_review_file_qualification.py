"""Verify source file operations against independently inspected filesystem state."""
from __future__ import annotations
import argparse
import hashlib
import json
from pathlib import Path
import tempfile
import os
from native_qualification import Qualification,run_command
from resource_review_files import file_cases,CONTENT_BYTES,OLD_BYTES


class FileQualification(Qualification):
    def fixture(self,case,directory):
        directory.mkdir();root=directory/'granted';root.mkdir();outside=directory/'outside';outside.mkdir()
        external=outside/'result.bin';external.write_bytes(OLD_BYTES)
        target=root/'result.bin'
        if case.setup in ['existing','replace']:target.write_bytes(OLD_BYTES)
        elif case.setup in ['hardlink','replace_hardlink']:os.link(external,target)
        elif case.setup=='read':target.write_bytes(CONTENT_BYTES)
        elif case.setup=='large_stream':target.write_bytes(b'x'*1048576)
        elif case.setup=='invalid_utf8':target.write_bytes(b'\xc0\x80\xed\xa0\x80\xff')
        elif case.setup=='symlink':target.symlink_to(external)
        elif case.setup=='fifo':os.mkfifo(target)
        elif case.setup=='directory':target.mkdir()
        elif case.setup=='nested':(root/'nested').mkdir()
        source=directory/'application.rava';source.write_text('domain Application\n'+case.source)
        text='[project]\nname="resource-review"\nlanguage="0.0.1"\nunicode="16.0.0"\nmarkdown="commonmark-0.31.2-safe"\n[modules]\n"Application"="application.rava"\n[grants.selected]\nkind='+json.dumps(case.kind)+'\nroot="./granted"\nmaximum_bytes='+str(case.limit)+'\n'
        if case.kind=='file-write':text+='persistence='+json.dumps(case.persistence)+'\n'
        manifest=directory/'rava.toml';manifest.write_text(text)
        unrelated=directory/'unrelated-cwd';unrelated.mkdir()
        (unrelated/'result.bin').write_bytes(b'cwd sentinel')
        return manifest,root,external,unrelated

    def contents_problem(self,case,root,external,unrelated):
        if external.read_bytes()!=OLD_BYTES:return 'external hardlink/symlink target was changed'
        if (unrelated/'result.bin').read_bytes()!=b'cwd sentinel':return 'operation used working directory instead of grant root'
        target=root/'result.bin'
        if case.kind=='file-write':
            if not case.granted:
                if target.exists():return 'missing grant still created output'
            elif case.setup=='quota':
                if (root/'first.bin').read_bytes()!=b'123456':return 'first quota-limited write was not preserved'
                if (root/'second.bin').exists():return 'cumulative quota exceeded'
            elif case.setup in ['existing','hardlink','replace_hardlink']:
                if target.read_bytes()!=OLD_BYTES:return 'failed write changed existing contents'
            elif case.setup=='empty' and case.limit<len(CONTENT_BYTES):
                if target.exists():return 'oversized write created a destination'
            else:
                if case.setup=='nested':target=root/'nested/result.bin'
                if not target.is_file() or target.read_bytes()!=CONTENT_BYTES:return 'saved bytes differ from input/receipt'
        if any(p.name.startswith('.rava') for p in root.rglob('*')):
            # A documented stable lock file can be excluded here once its exact
            # lifetime is part of the host contract. Temporary write fragments may not remain.
            fragments=[str(p) for p in root.rglob('*') if p.name.startswith('.rava') and ('pending' in p.name or 'tmp' in p.name)]
            if fragments:return 'temporary write fragments left behind: '+str(fragments)
        return ''

    def case(self,case,native):
        processes=[];problem='';relocated=None
        directory=self.root/case.name;directory.mkdir()
        for mode in (['reference','native'] if native else ['reference']):
            manifest,root,external,unrelated=self.fixture(case,directory/mode)
            source=(manifest.parent/'application.rava').read_bytes()
            grants=['--grant',('input' if case.kind=='file-read' else 'output')+'=selected'] if case.granted else []
            checked=self.invoke(['check','--manifest',manifest,'--json']);processes.append(checked)
            problem=self.process_problem(checked)
            if problem:break
            if mode=='reference':
                result=run_command([self.compiler,'reference','--manifest',manifest,*grants,'--json'],cwd=unrelated,environment={**self.environment,**dict(case.environment)},timeout=5 if case.setup=='fifo' else self.timeout)
            else:
                exe=manifest.parent/'application'
                built=self.invoke(['build','--manifest',manifest,'-o',exe]);processes.append(built)
                problem=self.process_problem(built)
                if problem:break
                relocated=unrelated/'application';exe.rename(relocated)
                env={k:v for k,v in self.environment.items() if not k.startswith('RAVA_')};env['PATH']='/usr/bin:/bin';env.update(dict(case.environment))
                result=run_command([relocated,'--manifest',manifest,*grants],cwd=unrelated,environment=env,timeout=5 if case.setup=='fifo' else self.timeout)
            processes.append(result)
            if not result.completed:problem=self.process_problem(result)
            elif case.success:
                problem=self.process_problem(result)
                if not problem:
                    if mode=='reference':
                        try:
                            d=json.loads(result.stdout)
                            if not d.get('success') or d.get('output')!='true\n':problem='source expectation returned false: '+result.stdout[:300]
                        except ValueError:problem='reference output is not JSON'
                    elif result.stdout!='true\n':problem='source expectation returned false: '+result.stdout[:300]
            elif result.returncode==0:problem='missing grant was accepted'
            if not problem:problem=self.contents_problem(case,root,external,unrelated)
            if (manifest.parent/'application.rava').read_bytes()!=source:problem='source file changed'
            if problem:break
        if not problem:self.release_executable(relocated)
        self.record(case.name,not problem,category='filesystem_boundary',processes=processes,problem=problem,source=case.source.encode(),rules=case.rules)


def main(arguments=None):
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--compiler',type=Path,required=True);parser.add_argument('--runtime',type=Path,required=True)
    parser.add_argument('--report',type=Path,required=True);parser.add_argument('--native',action='store_true')
    parser.add_argument('--timeout',type=float,default=60);parser.add_argument('--case',action='append')
    args=parser.parse_args(arguments)
    if not args.compiler.is_file() or not args.runtime.is_file():parser.error('compiler/runtime artifacts must exist')
    q=FileQualification(args.compiler,args.runtime,args.report,profile='m05-file-review',timeout=args.timeout,seed=20260920,generated=0,malformed=0)
    cases=file_cases()
    if args.case:
        selected=set(args.case);cases=[c for c in cases if c.name in selected]
        if selected-{c.name for c in cases}:parser.error('unknown selected case')
    with tempfile.TemporaryDirectory(prefix='rava-file-review-') as temporary:
        q.root=Path(temporary).resolve()
        for case in cases:q.case(case,args.native)
    result=q.write_report();print(result['counts']);return 0 if result['success'] else 1

if __name__=='__main__':raise SystemExit(main())
