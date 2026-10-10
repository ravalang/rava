"""Retained two-platform execution through four pending qualification packs."""
import hashlib
import os
from pathlib import Path
import sys

from .bounds import Budget, CaptureError
from .catalog_assembly import COMMON, fields
from .catalog_objects import digest
from .execution_io import Directory, Journal, failure, location, read_json, text
from .execution_plan import MACOS, LINUX, PROFILES, environment, load, manifest, native
from .execution_platform import checked_source, file_identity, read_selected, run_platform
from .execution_container import image_record, run_linux


def platform_result(value,target,source):
    fields(value,('target','status','source','semantic','release','helper','profiles'))
    if value['target']!=target or value['status']!='pending-review' or value['source']!=source:
        raise CaptureError('platform execution outcome or identity differs')
    fields(value['semantic'],COMMON)
    for key,item in value['semantic'].items():
        if key=='release_version': text(item)
        else: digest(item)
    for key in ('release','helper'):
        fields(value[key],('path','sha256','bytes') if key=='release' else ('sha256','bytes'))
        digest(value[key]['sha256'])
        if type(value[key]['bytes']) is not int or not 0<value[key]['bytes']<=512*1024*1024:
            raise CaptureError('platform artifact size exceeds its bound')
    if type(value['profiles']) is not list or len(value['profiles'])!=2:
        raise CaptureError('platform execution requires both profile rows')
    for row,profile in zip(value['profiles'],PROFILES):
        fields(row,('target','profile','pending','digest','length','status'))
        if row['target']!=target or row['profile']!=profile or row['status']!='pending-review':
            raise CaptureError('platform profile order or outcome differs')
        location(row['pending']);digest(row['digest'])
        if type(row['length']) is not int or not 0<row['length']<=16*1024*1024:
            raise CaptureError('platform pending index length exceeds its bound')
    # A new small tree transfers into the caller's admitted 32 KiB result arena.
    return {**value,'semantic':dict(value['semantic']),'release':dict(value['release']),
            'helper':dict(value['helper']),'profiles':[dict(row) for row in value['profiles']]}


def verify_result(value,target,source,directory,budget):
    result=platform_result(value,target,source)
    for row in result['profiles']:
        expected=Path(directory)/'profiles'/row['profile']/'pending/pending.json'
        if Path(row['pending'])!=expected:
            raise CaptureError('platform pending index is outside its exact retained destination')
        observed=file_identity(expected,budget,16*1024*1024)
        if observed!={'sha256':row['digest'],'bytes':row['length']}:
            raise CaptureError('platform pending index differs from its returned receipt')
    return result


def completed_rows(directory,budget):
    """Retain successful scopes from a partially failed platform sequence."""
    rows=[]
    for target,platform in ((MACOS,'macos'),(LINUX,'linux')):
        for profile in PROFILES:
            scope=directory/platform/'profiles'/profile
            receipt=scope/'result.json'
            if not receipt.exists():continue
            def select(value):
                fields(value,('digest','length','status'));digest(value['digest'])
                if value['status']!='pending-review' or type(value['length']) is not int or not 0<value['length']<=16*1024*1024:
                    raise CaptureError('completed profile receipt differs')
                return dict(value)
            value=read_selected(receipt,budget,select,64*1024)
            pending=scope/'pending/pending.json'
            if file_identity(pending,budget,16*1024*1024)!={'sha256':value['digest'],'bytes':value['length']}:
                raise CaptureError('completed profile pending index changed')
            rows.append({'target':target,'profile':profile,'pending':str(pending),**value})
    return rows


def source_module(workspace):
    if Path(__file__).resolve().parents[2]!=Path(workspace).resolve():
        raise CaptureError('execution must run the wrapper from its selected frozen workspace')


def run(filename):
    budget=Budget();budget.reserve(64*1024)
    plan=load(filename,budget)
    source_module(plan.value['workspace'])
    if sys.platform!='darwin' or os.uname().machine!='arm64':
        raise CaptureError('paired controller starts on its selected macOS arm64 host')
    with Directory(plan.output,budget) as directory:
        journal=Journal(directory);platforms=[]
        result={'schema':'rava.host-qualification-execution-result','version':1,
                'plan_digest':plan.digest,'source_manifest_digest':plan.source_digest,
                'source_commit':plan.source['commit'],'status':'failed','platforms':platforms,'profiles':[]}
        try:
            directory.write('plan.json',plan.raw);directory.write('source.json',plan.source_raw)
            journal.progress('macos',MACOS,status='running')
            mac=run_platform(plan.value['workspace'],plan.value['source_manifest'],plan.source,plan.source_raw,
                             plan.value['macos'],MACOS,directory.path/'macos',budget)
            platforms.append(verify_result(mac,MACOS,plan.source['commit'],directory.path/'macos',budget))
            journal.progress('linux',LINUX,status='running')
            linux=run_linux(plan,directory,budget)
            platforms.append(verify_result(linux,LINUX,plan.source['commit'],directory.path/'linux',budget))
            if platforms[0]['semantic']!=platforms[1]['semantic']:
                raise CaptureError('paired platform semantic identities differ')
            plan.check();directory.verify()
            result['profiles']=[row for platform in platforms for row in platform['profiles']]
            result['status']='pending-review'
            journal.progress('four-pending-packs',LINUX)
        except BaseException as error:
            result['failure']={'phase':journal.phase,'error':failure(error)}
            journal.failed(error,'controller')
            try: result['profiles']=completed_rows(directory.path,budget)
            except Exception as receipt_error:
                result['partial_receipt_error']=failure(receipt_error)
        finally:
            directory.json('execution.json',result)
            journal.close()
        return 0 if result['status']=='pending-review' else 1


def linux_inner(filename):
    if sys.platform!='linux' or os.uname().machine not in ('aarch64','arm64'):
        raise CaptureError('Linux inner execution requires its selected arm64 host')
    budget=Budget();budget.reserve(64*1024)
    _,value=read_json(filename,64*1024,budget)
    fields(value,('schema','version','workspace','source_manifest','output','source_manifest_sha256',
                  'source_commit','image','container','image_id','configuration'))
    if value['schema']!='rava.host-qualification-linux-inner' or type(value['version']) is not int or value['version']!=1:
        raise CaptureError('Linux execution control schema differs')
    expected={'workspace':'/workspace','source_manifest':'/snapshot/source.json','output':'/out/linux',
              'image':'/out/image.json','container':'/out/container-before.json'}
    if any(value[key]!=item for key,item in expected.items()):
        raise CaptureError('Linux execution control paths differ from their fixed mounts')
    source_module(value['workspace'])
    fields(value['configuration'],('target_directory','build_environment','native'))
    if value['configuration']['target_directory']!='/workspace/target':
        raise CaptureError('Linux Cargo target differs from its owned workspace')
    environment(value['configuration']['build_environment']);native(value['configuration']['native'],LINUX)
    raw,source=read_json(value['source_manifest'],1024*1024,budget);manifest(source)
    if hashlib.sha256(raw).hexdigest()!=value['source_manifest_sha256'] or source['commit']!=value['source_commit']:
        raise CaptureError('Linux snapshot differs from the selected source manifest')
    checked_source('/workspace',value['source_manifest'],source,raw,budget)
    image_raw,_=read_json(value['image'],1024*1024,budget)
    image=image_record(image_raw,value['image_id'],budget)
    _,containers=read_json(value['container'],1024*1024,budget)
    if type(containers) is not list or len(containers)!=1 or containers[0].get('Image')!=image['Id']:
        raise CaptureError('Linux container differs from its selected immutable image')
    result=run_platform('/workspace',value['source_manifest'],source,raw,value['configuration'],LINUX,
                        value['output'],budget,{'image':image,'container':containers[0]})
    return 0 if result['status']=='pending-review' else 1
