"""Offline Linux execution in one retained image/container/volume lifetime."""
import hashlib
import json
import os
import re
from pathlib import Path
import tarfile
import uuid

from configuration_catalog import _json
from benchmark import run_process
from .bounds import Budget, CaptureError, Limits
from .execution_io import Directory, Journal, location, text
from .execution_platform import file_identity, read_selected, process
from .execution_plan import LINUX, environment
from .inventory import path

ACL_PROBE = "import os,struct; p='/qualification/.acl-probe'; open(p,'w').close(); a=struct.pack('<I',2)+b''.join(struct.pack('<HHI',*r) for r in [(1,6,4294967295),(2,4,12345),(4,4,4294967295),(16,4,4294967295),(32,0,4294967295)]); os.setxattr(p,'system.posix_acl_access',a); assert os.getxattr(p,'system.posix_acl_access')==a; os.unlink(p)"
POLICY = ['--pull=never','--network=none','--read-only','--cap-drop=ALL','--security-opt=no-new-privileges']
INNER_SCRIPT = '''set -eu
cd /workspace
tar -xf /snapshot/source.tar
mkdir -p target
exec python3 -B tools/qualify_host_catalog.py --linux-inner /snapshot/inner.json
'''


def image_record(raw, expected, budget):
    from .catalog_objects import digest
    if type(expected) is not str or not expected.startswith('sha256:'):
        raise CaptureError('Docker image requires its immutable configuration digest')
    digest(expected[7:])
    budget.reserve(4096+65*len(raw))
    value=_json(raw)
    if type(value) is not list or len(value)!=1 or type(value[0]) is not dict:
        raise CaptureError('Docker image inspection requires one exact record')
    image=value[0]
    if image.get('Id')!=expected or image.get('Os')!='linux' or image.get('Architecture')!='arm64':
        raise CaptureError('Docker image differs from the selected Linux arm64 identity')
    return image


def image_environment(image):
    values=image.get('Config',{}).get('Env')
    if type(values) is not list or len(values)>64:
        raise CaptureError('Docker image needs a bounded environment inventory')
    selected={}
    seen=set()
    for row in values:
        text(row)
        if '=' not in row:
            raise CaptureError('Docker image environment entry is malformed')
        key,value=row.split('=',1)
        if not key or key in seen:
            raise CaptureError('Docker image environment names must be unique')
        seen.add(key)
        if key in ('PATH','HOME','RUSTUP_HOME'): selected[key]=value
    if set(selected)!={'PATH','HOME','RUSTUP_HOME'}:
        raise CaptureError('Docker image lacks its explicit build environment')
    selected.update(CARGO_HOME='/cargo',TMPDIR='/qualification',
                    RAVA_TREE_SITTER='/editor-tools/tree-sitter',XDG_CACHE_HOME='/workspace/target/editor-cache')
    environment(selected)
    return selected


def snapshot(plan,directory,command):
    directory.write('source.json',plan.source_raw)
    output=directory.path/'source.tar'
    command(['git','-C',plan.value['workspace'],'archive','--format=tar','-o',str(output),plan.source['commit']],
            'source-archive',60)
    identity=file_identity(output,directory.budget)
    # Git emits regular files and their ancestor directories. Every regular
    # member must join the complete manifest before the snapshot is mounted.
    budget=directory.budget
    with budget.scratch(256*len(plan.source['files'])+256*1024):
        seen=set(); count=total=0
        with tarfile.open(output,'r|') as archive:
            for member in archive:
                name=member.name.rstrip('/') if member.isdir() else member.name
                path(text(name))
                count+=1
                if count>2*65_536 or member.issym() or member.islnk():
                    raise CaptureError('source archive member inventory exceeds its contract')
                if member.isdir():
                    if not any(key.startswith(name+'/') for key in plan.source['files']):
                        raise CaptureError('source archive has an unexpected directory')
                else:
                    if not member.isfile() or name not in plan.source['files'] or name in seen or member.size<0:
                        raise CaptureError('source archive member differs from the complete manifest')
                    total+=member.size
                    if total>512*1024*1024:
                        raise CaptureError('source archive expansion exceeds its bound')
                    stream=archive.extractfile(member);sha=hashlib.sha256()
                    while block:=stream.read(64*1024):
                        budget.hash(len(block));sha.update(block)
                    if sha.hexdigest()!=plan.source['files'][name]:
                        raise CaptureError('source archive member digest differs')
                    seen.add(name)
                # Streaming reads need only the current TarInfo owner.
                archive.members.clear()
        if seen!=set(plan.source['files']):
            raise CaptureError('source archive omits a selected source')
    directory.json('archive.json',identity)
    directory.verify();plan.check()
    return identity


class Docker:
    def __init__(self, executable, environment_values, directory, budget):
        self.executable=executable; self.environment=environment_values
        self.directory=directory;self.budget=budget;self.sequence=0

    def command(self, arguments, phase, timeout=60):
        if self.sequence>=128:
            raise CaptureError('Docker command count exceeded')
        self.sequence+=1
        name=f'{self.sequence:03d}-{phase}'
        command=[self.executable,*arguments]
        self.directory.json(name+'.json',{'command':command,'cwd':str(self.directory.path),'environment':self.environment})
        self.directory.verify()
        with self.budget.scratch(4*1024*1024):
            record,out,err=run_process(command,self.directory.path,self.environment,self.directory.path/name,timeout=timeout)
            # Small retained outputs may leave the process workspace; their raw
            # log files already preserve all command output on every outcome.
            self.budget.reserve(4096+len(out)+len(err))
            self.directory.verify()
            return out

    def inspect(self, arguments, phase):
        raw=self.command(arguments,phase)
        self.budget.reserve(4096+65*len(raw))
        value=_json(raw)
        if type(value) is not list or len(value)!=1 or type(value[0]) is not dict:
            raise CaptureError('Docker inspection requires one exact record')
        return raw,value[0]


class Cleanup:
    """A reusable pre-admitted arena remains available after controller failure."""
    BYTES=8*1024*1024

    def __init__(self,executable,environment_values,parent,controller):
        controller.reserve(self.BYTES)
        self.budget=Budget(Limits(metadata=self.BYTES))
        self.directory=Directory(parent/'cleanup',self.budget)
        self.executable=executable;self.environment=environment_values;self.sequence=0

    def command(self,arguments,phase):
        if self.sequence>=64:raise CaptureError('container cleanup command count exceeded')
        self.sequence+=1;name=f'{self.sequence:03d}-{phase}'
        command=[self.executable,*arguments]
        self.directory.json(name+'.json',{'command':command,'environment':self.environment})
        with self.budget.scratch(4*1024*1024):
            record,raw,err=run_process(command,self.directory.path,self.environment,
                self.directory.path/name,timeout=60,log_limit=64*1024)
            self.budget.reserve(4096+len(raw))
            del record,err
            return raw

    def settle(self,name,phase):
        # A successful empty exact-name query proves an auto-removed preflight
        # is gone. Engine errors remain failures with their original logs.
        def present():
            identities=self.command(['ps','-a','--filter','name=^/'+name+'$',
                                     '--format','{{.ID}}'],phase+'-presence').strip()
            if identities and re.fullmatch(rb'[0-9a-f]{12,64}',identities) is None:
                raise CaptureError('owned container presence result differs')
            return bool(identities)
        result={'name':name,'status':'removed'}
        if present():
            try:
                self.command(['stop','-t','10',name],phase+'-stop')
                if present():
                    self.command(['wait',name],phase+'-wait')
                    raw=self.command(['inspect','--format','{{json .State}}',name],phase+'-state')
                    with self.budget.scratch(4096+65*len(raw)):
                        value=_json(raw)
                        if (type(value) is not dict or value.get('Running') is not False
                                or type(value.get('ExitCode')) is not int):
                            raise CaptureError('owned container settlement differs')
                        result={'name':name,'status':'stopped','exit_code':value['ExitCode']}
                        del value
            except Exception:
                # An auto-remove preflight may disappear after stop or wait.
                # A successful empty recheck proves removal; engine failures or
                # an entry that remains present preserve the operation error.
                if present():raise

        self.directory.json(f'{self.sequence:03d}-{phase}-settled.json',result)
        return result

    def close(self):
        self.directory.close()


def run_linux(plan,directory,budget):
    selected=plan.value['linux'];mac=plan.value['macos']['build_environment']
    client_environment={key:mac[key] for key in ('PATH','HOME','TMPDIR')}
    uid,gid=os.getuid(),os.getgid()
    name='rava-host-qualification-'+uuid.uuid4().hex
    volume='rava-qualification-'+uuid.uuid4().hex
    created=False;volume_created=False;resources={}
    with Directory(directory.path/'docker',budget) as logs:
        docker=Docker(selected['docker'],client_environment,logs,budget)
        journal=Journal(logs)
        cleanup=Cleanup(selected['docker'],client_environment,logs.path,budget)
        def stop_owned(container,phase):
            settled=cleanup.settle(container,phase)
            if settled['status']!='stopped':
                raise CaptureError('retained qualification container is missing')
            identity=cleanup.command(['inspect','--format','{{.Image}}',container],phase+'-image').strip()
            if identity!=selected['image'].encode('ascii'):
                raise CaptureError('settled container image differs')
            raw=cleanup.command(['inspect',container],phase+'-complete')
            return raw,{'Image':selected['image'],'State':{'Running':False,'ExitCode':settled['exit_code']}}

        try:
            image_raw=docker.command(['image','inspect',selected['image']],'image')
            image=image_record(image_raw,selected['image'],budget)
            directory.write('image.json',image_raw)
            with Directory(directory.path/'snapshot',budget) as source:
                def git(arguments,phase,timeout):
                    logs.json(phase+'.json',{'command':arguments,'cwd':plan.value['workspace'],'environment':mac})
                    return process(arguments,Path(plan.value['workspace']),mac,logs.path/phase,timeout,budget)
                archive_identity=snapshot(plan,source,git)
                inner={'schema':'rava.host-qualification-linux-inner','version':1,
                    'workspace':'/workspace','source_manifest':'/snapshot/source.json','output':'/out/linux',
                    'source_manifest_sha256':plan.source_digest,'source_commit':plan.source['commit'],
                    'image':'/out/image.json','container':'/out/container-before.json',
                    'image_id':selected['image'],
                    'configuration':{'target_directory':'/workspace/target',
                        'build_environment':image_environment(image),'native':selected['native']}}
                inner_identity=source.json('inner.json',inner,maximum=64*1024)
                budget.reserve(8192)
                observed=[(source.path/'source.tar',archive_identity),
                          (source.path/'source.json',{'sha256':plan.source_digest,'bytes':len(plan.source_raw)}),
                          (source.path/'inner.json',inner_identity),
                          (directory.path/'image.json',{'sha256':hashlib.sha256(image_raw).hexdigest(),'bytes':len(image_raw)})]
                def verify_inputs():
                    source.verify();directory.verify()
                    for filename,expected in observed:
                        if file_identity(filename,budget)!=expected:
                            raise CaptureError('retained Linux execution input changed')
                    source.verify();directory.verify()
                resources={'container':name,'qualification_volume':volume,'image':selected['image'],
                           'preflight_containers':[name+'-owner',name+'-acl'],
                           'status':'planned','source_commit':plan.source['commit']}
                directory.json('resources.json',resources)
                journal.progress('create-volume',LINUX,status='running')
                docker.command(['volume','create',volume],'volume-create');volume_created=True
                for suffix,extra,command in [('owner',['--cap-add=CHOWN','--user','0:0'],
                         ['chown',f'{uid}:{gid}','/qualification']),
                        ('acl',['--user',f'{uid}:{gid}'],['python3','-c',ACL_PROBE])]:
                    preflight=name+'-'+suffix
                    try:
                        docker.command(['run','--rm','--name',preflight,*POLICY,*extra,'-v',volume+':/qualification',
                                        selected['image'],*command],suffix+'-preflight',60)
                    except BaseException:
                        # --rm owns normal preflight cleanup. Stop its named
                        # container if the client failed while it remained alive.
                        cleanup.settle(preflight,suffix+'-failed')
                        raise
                args=['create','--name',name,*POLICY,'--user',f'{uid}:{gid}',
                    '--memory','7g','--memory-swap','7g',
                    '--tmpfs',f'/workspace:rw,exec,size=5g,uid={uid},gid={gid}',
                    '--tmpfs',f'/tmp:rw,exec,size=256m,uid={uid},gid={gid}',
                    '--tmpfs',f'/cargo:rw,size=64m,uid={uid},gid={gid}',
                    '-v',selected['registry']+':/cargo/registry:ro',
                    '-v',str(source.path)+':/snapshot:ro','-v',str(directory.path)+':/out:rw',
                    '-v',selected['tree_sitter']+':/editor-tools/tree-sitter:ro',
                    '-v',selected['wasi_stdlib']+':/usr/local/rustup/toolchains/1.96.0-aarch64-unknown-linux-gnu/lib/rustlib/wasm32-wasip2:ro',
                    '-v',volume+':/qualification:rw','-w','/workspace',
                    '-e','RAVA_QUALIFICATION_VOLUME='+volume,selected['image'],'sh','-ec',INNER_SCRIPT]
                verify_inputs()
                docker.command(args,'create');created=True
                container_raw,container=docker.inspect(['inspect',name],'before')
                if container.get('Image')!=image['Id']:
                    raise CaptureError('created container differs from the selected image')
                directory.write('container-before.json',container_raw)
                observed.append((directory.path/'container-before.json',
                    {'sha256':hashlib.sha256(container_raw).hexdigest(),'bytes':len(container_raw)}))
                verify_inputs()
                journal.progress('linux-execution',LINUX,status='running')
                docker.command(['start','-a',name],'execute',21_600)
                final_raw,final=stop_owned(name,'final')
                directory.write('container-after.json',final_raw)
                if final.get('Image')!=image['Id'] or final.get('State',{}).get('ExitCode')!=0:
                    raise CaptureError('Linux execution failed inside the selected container')
                verify_inputs();plan.check()
                from .execution import platform_result
                result=read_selected(directory.path/'linux/platform.json',budget,
                                     lambda value:platform_result(value,LINUX,plan.source['commit']))
                if result.get('status')!='pending-review' or result.get('target')!=LINUX or result.get('source')!=plan.source['commit']:
                    raise CaptureError('Linux platform receipt differs from execution')
                for row in result.get('profiles',[]):
                    expected='/out/linux/profiles/'+row['profile']+'/pending/pending.json'
                    if row.get('pending')!=expected:
                        raise CaptureError('Linux pending path differs from its retained mount')
                    row['pending']=str(directory.path/'linux/profiles'/row['profile']/'pending/pending.json')
                journal.progress('linux-settled',LINUX)
                return result
        except BaseException as error:
            journal.failed(error,LINUX)
            raise
        finally:
            if created:
                try:
                    raw,_=stop_owned(name,'retained')
                    directory.write('container-retained.json',raw)
                finally:
                    journal.close();cleanup.close()
            else:
                journal.close();cleanup.close()
