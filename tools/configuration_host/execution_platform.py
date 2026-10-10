"""Serialized paired release, helper and profile execution for one host."""
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import stat
import sys

from benchmark import run_process
from qualify_stdlib import build_lock, check_source
import release
from .bounds import Budget, CaptureError
from .catalog_assembly import COMMON
from .execution_io import (Directory, Journal, JournalProbes, failure, read_json, timed)
from .execution_plan import MACOS, LINUX, PROFILES, build_environment
from .inventory import FILE_FLAGS, MAX_PATH, Root, revision, path
from .qualification_live import run as live_run

WORKSPACE_BUILD = ['cargo','build','--workspace','--release','--frozen']
HELPER_BUILD = ['cargo','build','--release','--frozen','-p','rava-codegen','--example','catalog_qualification']
REGRESSIONS = ['test_configuration_driver.SelectedDriverTests.test_completed_tool_entry_and_key_retain_the_probed_driver',
               'test_configuration_host.NativeNamespaceTests.test_absent_search_pins_existing_parent_and_rejects_alias_appearance']
PLATFORM_REGRESSION = {
    MACOS:'test_configuration_macos_graph.InputTests.test_absence_appearance_and_missing_parent_replacement_invalidate',
    LINUX:'test_configuration_linux.LinuxClosureTests.test_preload_presence_and_later_appearance_fail'}


def process(command,cwd,environment,output,timeout,budget):
    # The runner's two mutable bytearrays and returned immutable buffers share
    # its 1 MiB output ceiling. Include copying, reader blocks and report JSON.
    with budget.scratch(4*1024*1024):
        record,stdout,stderr=run_process(command,cwd,environment,output,timeout=timeout)
        del stdout,stderr
        return record


@contextmanager
def effective_environment(selected, budget):
    # Ambient bytes are restored exactly after all release subprocesses settle.
    count = total = 0
    for key, value in os.environb.items():
        count += 1; total += len(key) + len(value)
        if count > 4096 or total > 1024*1024:
            raise CaptureError('controller environment restoration exceeds its bound')
    with budget.scratch(4096 + 8*total + 512*count):
        original = dict(os.environb)
        try:
            os.environ.clear(); os.environ.update(selected)
            yield
        finally:
            os.environb.clear(); os.environb.update(original)
            del original


def checked_source(workspace, manifest_path, source, source_raw, budget):
    with budget.scratch(2*1024*1024+4096):
        with Path(manifest_path).open('rb') as stream:
            current = stream.read(1024*1024+1)
        if current != source_raw:
            raise CaptureError('execution source manifest changed')
        del current
    return check_source(Path(workspace), source)


def file_identity(filename, budget, maximum=512*1024*1024):
    """Hash a stable no-follow file, with bounded buffers and pathname readback."""
    with budget.scratch(128*1024):
        descriptor = os.open(filename, FILE_FLAGS)
        try:
            before = os.fstat(descriptor)
            if not stat.S_ISREG(before.st_mode) or not 0 <= before.st_size <= maximum:
                raise CaptureError('execution artifact is not a bounded regular file')
            sha, count = hashlib.sha256(), 0
            while block := os.read(descriptor,64*1024):
                count += len(block); budget.hash(len(block)); sha.update(block)
                if count > maximum:
                    raise CaptureError('execution artifact grew beyond its bound')
            if (count != before.st_size or revision(os.fstat(descriptor)) != revision(before)
                    or revision(os.stat(filename,follow_symlinks=False)) != revision(before)):
                raise CaptureError('execution artifact changed while hashing')
            return {'sha256':sha.hexdigest(),'bytes':count}
        finally:
            os.close(descriptor)


def copy_helper(source, destination, budget):
    """Pin the built helper's parent; publish its exact verified bytes once."""
    before = budget.retained
    with Root(Path(source).parent,budget) as root:
        metadata = os.stat(Path(source).name,dir_fd=root.fd,follow_symlinks=False)
        if not stat.S_ISREG(metadata.st_mode) or not 0 < metadata.st_size <= 128*1024*1024:
            raise CaptureError('qualification helper exceeds its byte bound')
        expected = root.capture_file(Path(source).name)
        descriptor = os.open(Path(source).name,FILE_FLAGS,dir_fd=root.fd)
        output = None
        try:
            original = os.fstat(descriptor)
            if original.st_size > 128*1024*1024:
                raise CaptureError('qualification helper exceeds its byte bound')
            destination.verify()
            output = os.open('catalog_qualification',os.O_WRONLY|os.O_CREAT|os.O_EXCL|
                             os.O_NOFOLLOW|os.O_CLOEXEC,0o755,dir_fd=destination.fd)
            sha, length = hashlib.sha256(),0
            with budget.scratch(128*1024):
                while block := os.read(descriptor,64*1024):
                    length += len(block)
                    if length > expected['length']:
                        raise CaptureError('qualification helper grew while copying')
                    budget.hash(len(block));sha.update(block)
                    view=memoryview(block)
                    while view:
                        written=os.write(output,view)
                        if written<=0: raise CaptureError('qualification helper write made no progress')
                        view=view[written:]
                del block,view
            if (length != expected['length'] or sha.hexdigest()!=expected['digest']
                    or revision(os.fstat(descriptor)) != revision(original)):
                raise CaptureError('qualification helper changed while copying')
            os.fchmod(output,0o755)
            os.close(output);output=None
            root.verify(True);destination.verify()
            copied=file_identity(destination.path/'catalog_qualification',budget,128*1024*1024)
            if copied != {'sha256':expected['digest'],'bytes':expected['length']}:
                raise CaptureError('copied qualification helper differs from its build')
        finally:
            if output is not None: os.close(output)
            os.close(descriptor)
    del root,expected
    budget.release(budget.retained-before)
    return copied


def read_selected(filename,budget,select,maximum=1024*1024):
    """Transfer a caller-admitted small projection, then drop decoded scratch."""
    before=budget.retained
    def project():
        raw,value=read_json(filename,maximum,budget)
        return select(value)
    result=project()
    budget.release(budget.retained-before)
    return result


def _release_report(value,source,target,budget):
    if type(value) is not dict or value.get('status')!='passed' or value.get('target')!=target:
        raise CaptureError('execution release report source, target or outcome differs')
    identity=value.get('source')
    if (type(identity) is not dict or set(identity)!= {'commit','clean','manifest_sha256'}
            or identity['clean'] is not True):
        raise CaptureError('execution release report source, target or outcome differs')
    # Match benchmark.source_identity's exact sorted JSON spelling. The sorted
    # item table and escaped key/chunk strings and bytes coexist while streaming.
    def source_digest():
        sha=hashlib.sha256();fragments=fragment=encoded=None
        try:
            fragments=json.JSONEncoder(sort_keys=True).iterencode(source['files'])
            for fragment in fragments:
                encoded=fragment.encode()
                budget.hash(len(encoded));sha.update(encoded)
            return sha.hexdigest()
        finally:
            if fragments is not None:fragments.close()
            sha=fragments=fragment=encoded=None
    with budget.scratch(4096+128*len(source['files'])+16*MAX_PATH):
        observed=source_digest()
        if identity != {'commit':source['commit'],'clean':True,'manifest_sha256':observed}:
            raise CaptureError('execution release report source, target or outcome differs')
    archive=value.get('archive')
    if (type(archive) is not dict or set(archive)!={'path','sha256','bytes'}
            or type(archive['path']) is not str or '/' in archive['path']
            or not archive['path'].endswith('.tar.gz') or archive['path'] in ('.','..')
            or type(archive['bytes']) is not int or not 0<archive['bytes']<=512*1024*1024):
        raise CaptureError('execution release archive record differs')
    from .catalog_objects import digest
    digest(archive['sha256'])
    path(archive['path'])
    return dict(archive)


SUMMARY_KEYS=frozenset({'schema','version','status','target','source','archive','report'})


def _release_summary(directory,source,target,budget):
    """The release outcome from its small summary, bound to the complete report.

    The report grows with the bundled library, so it is hashed, not decoded
    (Design 116, decision 4)."""
    def select(value):
        if (type(value) is not dict or set(value)!=SUMMARY_KEYS
                or value['schema']!='rava.release-summary'
                or type(value['version']) is not int or value['version']!=1):
            raise CaptureError('execution release summary differs')
        report=value['report']
        if (type(report) is not dict or set(report)!={'sha256','bytes'}
                or type(report['bytes']) is not int or not 0<report['bytes']<=512*1024*1024):
            raise CaptureError('execution release summary differs')
        from .catalog_objects import digest
        digest(report['sha256'])
        return _release_report(value,source,target,budget),dict(report)
    archive,report=read_selected(directory/'summary.json',budget,select,64*1024)
    if file_identity(directory/'report.json',budget)!=report:
        raise CaptureError('execution release report differs from its summary')
    return archive


def run_profile(options,destination,source_check):
    """One fresh owner/ledger; only its small receipt leaves the scope."""
    budget=Budget()
    # The complete live option tree is a new owner, bounded before capture.
    budget.reserve(512*1024)
    with Directory(destination,budget) as directory:
        journal=Journal(directory)
        try:
            with Directory(directory.path/'stages',budget):
                pass
            directory.json('options.json',options)
            probes=JournalProbes(budget,directory)
            journal.progress('profile-start',options['target'],options['profile'],'running')
            source_check()
            with timed(3600):
                receipt=live_run(options,budget,probes,lambda phase:journal.progress(
                    phase,options['target'],options['profile']))
            source_check()
            journal.progress('profile-settled',options['target'],options['profile'])
            directory.json('result.json',receipt,reserved=True)
            return receipt
        except BaseException as error:
            journal.failed(error,options['target'],options['profile'])
            raise
        finally:
            journal.close()


def run_platform(workspace,manifest_path,source,source_raw,configuration,target,destination,budget,image=None):
    """Inputs are admitted controller owners; returned rows transfer 32 KiB."""
    budget.reserve(32*1024)
    workspace=Path(workspace);target_directory=Path(configuration['target_directory'])
    environment=build_environment(configuration,target,target_directory,workspace)
    with Directory(destination,budget) as directory:
        journal=Journal(directory)
        def source_check():
            directory.verify()
            checked_source(workspace,manifest_path,source,source_raw,budget)
        try:
            directory.write('source.json',source_raw)
            directory.json('build-environment.json',environment)
            source_check()
            with build_lock(target_directory):
                for key,command,timeout in [('workspace',WORKSPACE_BUILD,7200),('helper',HELPER_BUILD,1800)]:
                    journal.progress(key+'-build',target,status='running')
                    directory.json(key+'-command.json',{'command':command,'cwd':str(workspace),'environment':environment})
                    with timed(timeout+30):
                        record=process(command,workspace,environment,directory.path/(key+'-build'),timeout,budget)
                    source_check()
                    journal.progress(key+'-built',target)
                arguments=['--workspace',str(workspace),'--source-manifest',str(manifest_path),
                           '--output',str(directory.path/'release'),'--native-optimization=-O0']
                directory.json('release-invocation.json',{'call':'release.main','arguments':arguments,
                    'pid':os.getpid(),'executable':sys.executable,'environment':environment})
                journal.progress('release',target,status='running')
                with effective_environment(environment,budget),timed(3600):
                    if release.main(arguments)!=0:
                        raise CaptureError('paired release qualification failed')
                source_check()
            archive=_release_summary(directory.path/'release',source,target,budget)
            bundle=directory.path/'release'/archive['path']
            if file_identity(bundle,budget)!={key:archive[key] for key in ('sha256','bytes')}:
                raise CaptureError('paired release archive changed')
            with Directory(directory.path/'helper',budget) as helper_directory:
                helper=copy_helper(target_directory/'release/examples/catalog_qualification',helper_directory,budget)
                provenance={'source':source['commit'],'build_command':HELPER_BUILD,'helper_sha256':helper['sha256']}
                helper_directory.json('build.json',{'provenance':provenance,'file':helper,'environment':environment,
                    'source_manifest_sha256':hashlib.sha256(source_raw).hexdigest(),'rust_toolchain':'1.96.0'})
            extracted=release.extract(bundle,directory.path/'extracted')
            release.verify_checksums(extracted)
            semantic=read_selected(extracted/'share/rava/configuration-base/base-release.json',budget,
                                  lambda value:{key:value[key] for key in COMMON})
            source_check();journal.progress('paired-artifacts-retained',target)
            names=[*REGRESSIONS,PLATFORM_REGRESSION[target]]
            command=[sys.executable,'-B','-m','unittest',*names,'-q']
            regress_env={**environment,'PYTHONPATH':str(workspace/'tools')}
            directory.json('regressions-command.json',{'command':command,'cwd':str(workspace),'environment':regress_env})
            with timed(330):
                record=process(command,workspace,regress_env,directory.path/'regressions',300,budget)
            regressions={'status':'passed','checks':['entry-substitution','candidate-appearance'],
                         'source':source['commit'],'tests':names,'command':command,'process':record}
            directory.json('regressions.json',regressions)
            with Directory(directory.path/'profiles',budget):
                pass
            rows=[]
            for profile in PROFILES:
                selected=directory.path/'profiles'/profile
                options={'target':target,'profile':profile,'paths':{
                    'base':str(extracted/'share/rava/configuration-base'),'release':str(extracted),
                    'helper':str(directory.path/'helper'),'standard':str(extracted/'share/rava/stdlib'),
                    'fixtures':str(workspace/'tools/fixtures/configuration-host/qualification'),
                    **{key:configuration['native'][key] for key in ('tool','sysroot','resource')},
                    'stages':str(selected/'stages'),'destination':str(selected/'pending')},
                    'entries':configuration['native']['entries'],'helper_entry':'catalog_qualification',
                    'provenance':provenance,'regressions':regressions,'image':image}
                journal.progress('profile-'+profile,target,status='running')
                def paired_check():
                    source_check()
                    if file_identity(directory.path/'helper/catalog_qualification',budget,128*1024*1024)!=helper:
                        raise CaptureError('retained helper changed around profile')
                    release.verify_checksums(extracted)
                receipt=run_profile(options,selected,paired_check)
                rows.append({'target':target,'profile':profile,'pending':str(selected/'pending/pending.json'),**receipt})
                journal.progress('profile-'+profile+'-settled',target)
            result={'target':target,'status':'pending-review','source':source['commit'],'semantic':semantic,
                    'release':archive,'helper':helper,'profiles':rows}
            directory.json('platform.json',result)
            source_check()
            return result
        except BaseException as error:
            journal.failed(error,target)
            raise
        finally:
            journal.close()
