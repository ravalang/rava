"""Offline container lifetime and exact four-pack handoff boundaries."""
import copy
import hashlib
import io
import json
from pathlib import Path
import tarfile
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.catalog_assembly import COMMON
from configuration_host.execution import platform_result, verify_result
from configuration_host.execution_container import Cleanup, Docker, image_environment, image_record, run_linux, snapshot
from configuration_host.execution_io import Directory
from configuration_host.execution_plan import MACOS, LINUX
from configuration_host.execution_platform import process
from test_configuration_execution import plan


def image():
    return {'Id':'sha256:'+'a'*64,'Os':'linux','Architecture':'arm64',
            'Config':{'Env':['PATH=/bin:/usr/bin','HOME=/home/rava','RUSTUP_HOME=/rustup']}}


def result(target=LINUX):
    return {'target':target,'status':'pending-review','source':'a'*40,
            'semantic':{key:'a'*64 for key in COMMON},
            'release':{'path':'release.tar.gz','sha256':'b'*64,'bytes':1},
            'helper':{'sha256':'c'*64,'bytes':1},
            'profiles':[{'target':target,'profile':profile,'pending':f'/out/linux/profiles/{profile}/pending/pending.json',
                'digest':hashlib.sha256(b'pack').hexdigest(),'length':4,'status':'pending-review'}
                for profile in ('development','release')]}


class ContainerTests(unittest.TestCase):
    def test_inspected_image_environment_is_closed_and_explicit(self):
        value=image();parsed=image_record(json.dumps([value]).encode(),value['Id'],Budget())
        self.assertEqual(image_environment(parsed)['CARGO_HOME'],'/cargo')
        for key,wrong in [('Id','sha256:'+'b'*64),('Architecture','amd64'),('Os','darwin')]:
            broken=copy.deepcopy(value);broken[key]=wrong
            with self.assertRaises(CaptureError):image_record(json.dumps([broken]).encode(),value['Id'],Budget())
        value['Config']['Env'].append('HOME=/different')
        with self.assertRaises(CaptureError):image_environment(value)

    def execute(self,root,fail=False):
        value=plan(root);budget=Budget();selected=SimpleNamespace(value=value,source_raw=b'{}',
            source={'commit':'a'*40,'timestamp':1,'files':{}},source_digest=hashlib.sha256(b'{}').hexdigest(),check=lambda:None)
        commands=[];running=False
        with Directory(Path(value['output']),budget) as directory:
            def command(_self,args,phase,timeout=60):
                nonlocal running
                commands.append(args)
                if args[:2]==['image','inspect']:return json.dumps([image()]).encode()
                if isinstance(_self,Cleanup):
                    with _self.budget.scratch(4*1024*1024):pass
                if args[0]=='ps':return b'123456789abc'
                if args[0]=='inspect':
                    if '{{.Image}}' in args:return image()['Id'].encode()
                    state={'Running':running,'ExitCode':0}
                    return json.dumps(state if '--format' in args else [{'Image':image()['Id'],'State':state}]).encode()
                if args[0]=='start':
                    running=True
                    if fail=='metadata':
                        budget.reserve(budget.limits.metadata-budget.retained)
                        raise CaptureError('metadata exhausted after start')
                    if fail:raise RuntimeError('attach failure')
                    (directory.path/'linux').mkdir()
                    (directory.path/'linux/platform.json').write_text(json.dumps(result()))
                    running=False
                if args[0]=='stop':running=False
                return b''
            def captured(plan,directory,command):
                directory.write('source.json',plan.source_raw);directory.write('source.tar',b'snapshot')
                return {'sha256':hashlib.sha256(b'snapshot').hexdigest(),'bytes':8}
            with patch.object(Docker,'command',command),patch.object(Cleanup,'command',command),\
                 patch('configuration_host.execution_container.snapshot',side_effect=captured):
                if fail:
                    with self.assertRaisesRegex(CaptureError if fail=='metadata' else RuntimeError,
                                                'metadata exhausted' if fail=='metadata' else 'attach failure'):
                        run_linux(selected,directory,budget)
                    output=None
                else:output=run_linux(selected,directory,budget)
            self.assertTrue((directory.path/'resources.json').exists())
            self.assertTrue((directory.path/'container-retained.json').exists())
            self.assertFalse(any(args[0]=='rm' or args[:2]==['volume','rm'] for args in commands))
            create=next(args for args in commands if args[0]=='create')
            for required in ('--pull=never','--network=none','--read-only','--cap-drop=ALL'):
                self.assertIn(required,create)
            self.assertEqual(create[create.index('--memory')+1],'7g')
            if fail:
                self.assertTrue(any(args[0]=='stop' for args in commands))
                self.assertTrue((directory.path/'docker/failure.json').exists())
            else:
                self.assertTrue(all(row['pending'].startswith(str(directory.path/'linux')) for row in output['profiles']))
            return commands

    def test_success_retains_same_image_container_and_volume(self):
        with tempfile.TemporaryDirectory() as temp:self.execute(Path(temp))

    def test_attach_failure_stops_and_retains_owned_container(self):
        with tempfile.TemporaryDirectory() as temp:self.execute(Path(temp),fail=True)

    def test_post_start_metadata_failure_still_uses_preadmitted_cleanup(self):
        with tempfile.TemporaryDirectory() as temp:self.execute(Path(temp),fail='metadata')

    def test_auto_removed_preflight_settles_after_stop_or_wait_race(self):
        for during_wait in (False,True):
            with self.subTest(during_wait=during_wait),tempfile.TemporaryDirectory() as temp:
                budget=Budget();cleanup=Cleanup('/docker',{},Path(temp),budget)
                calls=[];queries=0
                def command(args,phase):
                    nonlocal queries
                    calls.append(args[0])
                    if args[0]=='ps':
                        queries+=1
                        return b'123456789abc' if queries<=(2 if during_wait else 1) else b''
                    if args[0]=='wait':raise RuntimeError('No such container')
                    return b''
                try:
                    with patch.object(cleanup,'command',side_effect=command):
                        self.assertEqual(cleanup.settle('preflight','failure')['status'],'removed')
                    self.assertEqual('wait' in calls,during_wait)
                finally:cleanup.close()

    def test_archive_members_join_complete_original_manifest(self):
        for malformed in (False,True):
            with self.subTest(malformed=malformed),tempfile.TemporaryDirectory() as temp:
                value=plan(Path(temp));budget=Budget();raw=b'original'
                selected=SimpleNamespace(value=value,source_raw=b'{}',check=lambda:None,
                    source={'commit':'a'*40,'files':{'folder/item':hashlib.sha256(raw).hexdigest()}})
                with Directory(Path(value['output']),budget) as directory:
                    def archive(args,phase,timeout):
                        with tarfile.open(directory.path/'source.tar','w') as bundle:
                            row=tarfile.TarInfo('folder');row.type=tarfile.DIRTYPE;bundle.addfile(row)
                            row=tarfile.TarInfo('folder/item');row.size=len(raw)
                            if malformed:row.type=tarfile.SYMTYPE;row.linkname='/outside';bundle.addfile(row)
                            else:bundle.addfile(row,io.BytesIO(raw))
                    if malformed:
                        with self.assertRaises(CaptureError):snapshot(selected,directory,archive)
                    else:self.assertGreater(snapshot(selected,directory,archive)['bytes'],0)

    def test_exact_platform_rows_and_pending_bytes_are_verified(self):
        value=result()
        for mutation in (lambda v:v['profiles'].reverse(),lambda v:v['profiles'].pop(),
                         lambda v:v['profiles'][0].update(length=True),
                         lambda v:v.update(source='b'*40)):
            broken=copy.deepcopy(value);mutation(broken)
            with self.assertRaises(CaptureError):platform_result(broken,LINUX,'a'*40)
        with tempfile.TemporaryDirectory() as temp:
            root=Path(temp)
            for row in value['profiles']:
                destination=root/'profiles'/row['profile']/'pending/pending.json'
                destination.parent.mkdir(parents=True);destination.write_bytes(b'pack');row['pending']=str(destination)
            verify_result(value,LINUX,'a'*40,root,Budget())
            Path(value['profiles'][0]['pending']).write_bytes(b'fake')
            with self.assertRaises(CaptureError):verify_result(value,LINUX,'a'*40,root,Budget())


class ControllerTests(unittest.TestCase):
    def test_four_rows_and_partial_failure_remain_bound_to_retained_bytes(self):
        from configuration_host.execution import run
        from test_configuration_execution_platform import PlatformTests
        for mismatch in (False,True):
            with self.subTest(mismatch=mismatch),tempfile.TemporaryDirectory() as temp:
                value,source,source_raw=PlatformTests().fixture(temp)
                selected=Path(temp)/'plan.json';selected.write_text(json.dumps(value))
                def saved(target,destination):
                    destination.mkdir()
                    record=result(target)
                    for row in record['profiles']:
                        scope=destination/'profiles'/row['profile'];pending=scope/'pending/pending.json'
                        pending.parent.mkdir(parents=True);pending.write_bytes(b'pack')
                        row['pending']=str(pending)
                        (scope/'result.json').write_text(json.dumps({key:row[key] for key in ('digest','length','status')}))
                    return record
                def macos(*args):return saved(MACOS,args[6])
                def linux(plan,directory,budget):
                    record=saved(LINUX,directory.path/'linux')
                    if mismatch:record['semantic']['compiler']='f'*64
                    return record
                with patch('configuration_host.execution.source_module'),\
                     patch('configuration_host.execution.run_platform',side_effect=macos),\
                     patch('configuration_host.execution.run_linux',side_effect=linux),\
                     patch('configuration_host.execution.sys.platform','darwin'),\
                     patch('configuration_host.execution.os.uname',return_value=SimpleNamespace(machine='arm64')):
                    status=run(selected)
                record=json.loads((Path(value['output'])/'execution.json').read_bytes())
                self.assertEqual(status,int(mismatch))
                self.assertEqual(record['status'],'failed' if mismatch else 'pending-review')
                self.assertEqual(len(record['profiles']),4)
                self.assertEqual(record['source_commit'],source['commit'])
                if mismatch:self.assertIn('semantic',record['failure']['error']['description'])


if __name__=='__main__':unittest.main()
