"""Paired execution ordering and profile lifetime tests with physical artifacts."""
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from benchmark import source_identity
from qualify_stdlib import build_lock
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.catalog_assembly import COMMON
from configuration_host.execution_io import Directory
from configuration_host.execution_plan import MACOS, LINUX
from configuration_host.execution_platform import copy_helper, run_platform, process, _release_report, _release_summary
from release import write_summary
from test_configuration_execution import plan


class PlatformTests(unittest.TestCase):
    def fixture(self,temp):
        value=plan(Path(temp));root=Path(value['workspace'])
        (root/'rust-toolchain.toml').write_text('[toolchain]\nchannel = "1.96.0"\n')
        source={'commit':'a'*40,'timestamp':1,'files':{'rust-toolchain.toml':hashlib.sha256((root/'rust-toolchain.toml').read_bytes()).hexdigest()}}
        raw=json.dumps(source).encode();Path(value['source_manifest']).write_bytes(raw)
        target=Path(value['macos']['target_directory'])
        (target/'release/examples').mkdir(parents=True)
        (target/'release/examples/catalog_qualification').write_bytes(b'executable')
        return value,source,raw

    def test_build_release_extract_and_profiles_are_serial_and_recorded(self):
        with tempfile.TemporaryDirectory() as temp:
            value,source,raw=self.fixture(temp);events=[];profiles=[]
            output=Path(value['output']);target=Path(value['macos']['target_directory'])
            def process(command,cwd,env,directory,timeout):
                directory.mkdir()
                events.append(('process',command))
                if command[0]=='cargo':
                    with self.assertRaises(ValueError):
                        with build_lock(target): pass
                return {'command':command,'status':'passed','exit_code':0},b'',b''
            def release(arguments):
                events.append(('release',arguments))
                self.assertEqual(os.environ['CARGO_BUILD_JOBS'],'6')
                with self.assertRaises(ValueError):
                    with build_lock(target): pass
                directory=Path(arguments[arguments.index('--output')+1]);directory.mkdir()
                (directory/'release.tar.gz').write_bytes(b'archive')
                produced=source_identity(Path(value['workspace']),Path(value['source_manifest']))
                report={'status':'passed','target':MACOS,'source':{key:item for key,item in produced.items() if key!='files'},
                    'archive':{'path':'release.tar.gz','sha256':hashlib.sha256(b'archive').hexdigest(),'bytes':7}}
                (directory/'report.json').write_text(json.dumps(report));write_summary(directory,report);return 0
            def extract(bundle,destination):
                events.append(('extract',str(bundle)));root=destination/'rava'
                (root/'share/rava/configuration-base').mkdir(parents=True)
                (root/'share/rava/configuration-base/base-release.json').write_text(json.dumps({key:'a'*64 for key in COMMON}))
                return root
            def profile(options,destination,check):
                events.append(('profile',options['profile']));profiles.append(options)
                check();destination.mkdir();(destination/'pending').mkdir()
                return {'digest':'b'*64,'length':1,'status':'pending-review'}
            with patch('configuration_host.execution_platform.run_process',side_effect=process), \
                 patch('configuration_host.execution_platform.release.main',side_effect=release), \
                 patch('configuration_host.execution_platform.release.extract',side_effect=extract), \
                 patch('configuration_host.execution_platform.release.verify_checksums'), \
                 patch('configuration_host.execution_platform.run_profile',side_effect=profile):
                result=run_platform(value['workspace'],value['source_manifest'],source,raw,value['macos'],MACOS,output,Budget())
            self.assertEqual([row[0] for row in events],['process','process','release','extract','process','profile','profile'])
            self.assertEqual([row['profile'] for row in result['profiles']],['development','release'])
            self.assertIsNot(profiles[0],profiles[1])
            self.assertEqual(profiles[0]['provenance']['helper_sha256'],hashlib.sha256(b'executable').hexdigest())
            self.assertEqual(json.loads((output/'release-invocation.json').read_bytes())['call'],'release.main')
            self.assertEqual((output/'helper/catalog_qualification').read_bytes(),b'executable')
            self.assertEqual((output/'source.json').read_bytes(),raw)
            self.assertEqual(result['status'],'pending-review')

    def test_release_source_matches_actual_producer_and_rejects_changed_identity(self):
        with tempfile.TemporaryDirectory() as temp:
            value,source,raw=self.fixture(temp);root=Path(value['workspace'])
            name='caf\u00e9 "\U0001f331".rava'
            (root/name).write_bytes(b'domain Unicode\r\n')
            source['files']={**source['files'],name:hashlib.sha256((root/name).read_bytes()).hexdigest()}
            Path(value['source_manifest']).write_text(json.dumps(source))
            produced=source_identity(root,Path(value['source_manifest']))
            identity={key:item for key,item in produced.items() if key!='files'}
            archive={'path':'release.tar.gz','sha256':hashlib.sha256(b'archive').hexdigest(),'bytes':7}
            for target in (MACOS,LINUX):
                report={'status':'passed','target':target,'source':identity,'archive':archive}
                budget=Budget()
                self.assertEqual(_release_report(report,source,target,budget),archive)
                self.assertEqual(budget.retained,0)
                self.assertEqual(budget.hashed,len(json.dumps(source['files'],sort_keys=True).encode()))
                mutations=[{**identity,'commit':'b'*40},{**identity,'manifest_sha256':'b'*64},
                           *({**identity,'clean':clean} for clean in (False,1,0,None)),
                           {**identity,'timestamp':1},{**identity,'files':source['files']},
                           *({key:item for key,item in identity.items() if key!=missing}
                             for missing in identity)]
                for altered in mutations:
                    with self.subTest(target=target,source=altered),self.assertRaises(CaptureError):
                        _release_report({**report,'source':altered},source,target,Budget())
                short=Budget(Limits(metadata=1))
                with patch('configuration_host.execution_platform.json.JSONEncoder',side_effect=AssertionError('unadmitted encoding')):
                    with self.assertRaises(CaptureError):
                        _release_report(report,source,target,short)
                self.assertEqual(short.retained,0)
                limited=Budget(Limits(hash_work=1))
                with self.assertRaises(CaptureError):_release_report(report,source,target,limited)
                self.assertEqual(limited.retained,0)

    def test_release_summary_binds_the_complete_report_without_decoding_it(self):
        with tempfile.TemporaryDirectory() as temp:
            value,source,raw=self.fixture(temp);root=Path(value['workspace'])
            produced=source_identity(root,Path(value['source_manifest']))
            archive={'path':'release.tar.gz','sha256':hashlib.sha256(b'archive').hexdigest(),'bytes':7}
            # A report larger than any decoding bound: one command record per row.
            report={'status':'passed','target':MACOS,'archive':archive,
                    'source':{key:item for key,item in produced.items() if key!='files'},
                    'installation':{'commands':[{'label':f'command-{index}','stdout':'x'*512}
                                                for index in range(4096)]}}
            directory=Path(temp)/'release';directory.mkdir()
            (directory/'report.json').write_text(json.dumps(report));write_summary(directory,report)
            self.assertGreater((directory/'report.json').stat().st_size,2*1024*1024)
            budget=Budget()
            self.assertEqual(_release_summary(directory,source,MACOS,budget),archive)
            self.assertEqual(budget.retained,0)
            summary=json.loads((directory/'summary.json').read_text())
            def refused(change):
                changed=json.loads(json.dumps(summary));change(changed)
                (directory/'summary.json').write_text(json.dumps(changed))
                with self.assertRaises(CaptureError):_release_summary(directory,source,MACOS,Budget())
            refused(lambda s:s.update(extra=True))
            refused(lambda s:s.pop('report'))
            refused(lambda s:s.update(schema='rava.release-report'))
            refused(lambda s:s.update(version=True))
            refused(lambda s:s['report'].update(sha256='0'*64))
            refused(lambda s:s['report'].update(bytes=s['report']['bytes']+1))
            refused(lambda s:s.update(status='failed'))
            refused(lambda s:s.update(target=LINUX))
            (directory/'summary.json').write_text(json.dumps(summary))
            with (directory/'report.json').open('a') as stream:stream.write(' ')
            with self.assertRaisesRegex(CaptureError,'differs from its summary'):
                _release_summary(directory,source,MACOS,Budget())
            (directory/'summary.json').unlink()
            with self.assertRaises((CaptureError,OSError)):_release_summary(directory,source,MACOS,Budget())

    def test_failed_build_retains_command_and_failure_and_stops(self):
        with tempfile.TemporaryDirectory() as temp:
            value,source,raw=self.fixture(temp);output=Path(value['output'])
            with patch('configuration_host.execution_platform.run_process',side_effect=RuntimeError('failed build')) as process:
                with self.assertRaisesRegex(RuntimeError,'failed build'):
                    run_platform(value['workspace'],value['source_manifest'],source,raw,value['macos'],MACOS,output,Budget())
            self.assertEqual(process.call_count,1)
            self.assertTrue((output/'workspace-command.json').is_file())
            self.assertEqual(json.loads((output/'failure.json').read_bytes())['phase'],'workspace-build')
            self.assertFalse((output/'release').exists())

    def test_helper_copy_rechecks_original_and_create_only_output(self):
        with tempfile.TemporaryDirectory() as temp:
            source=Path(temp)/'helper';source.write_bytes(b'original');budget=Budget()
            with Directory(Path(temp)/'copy',budget) as destination:
                before=budget.retained
                result=copy_helper(source,destination,budget)
                self.assertEqual(budget.retained,before)
                self.assertEqual(result['sha256'],hashlib.sha256(b'original').hexdigest())
                with self.assertRaises(FileExistsError):copy_helper(source,destination,budget)
                self.assertEqual((destination.path/'catalog_qualification').read_bytes(),b'original')
            with Directory(Path(temp)/'changed',budget) as destination:
                from configuration_host.execution_platform import file_identity
                def changed(*args,**kwargs):
                    source.write_bytes(b'changed!')
                    return file_identity(*args,**kwargs)
                # Mutation before the final root verification is caught physically.
                from configuration_host.inventory import Root
                original=Root.verify
                def verify(root,content=True):
                    source.write_bytes(b'changed!');return original(root,content)
                with patch('configuration_host.execution_platform.Root.verify',verify):
                    with self.assertRaises(CaptureError):copy_helper(source,destination,budget)

    def test_process_allowance_is_admitted_before_spawn(self):
        for limit,passes in ((4*1024*1024-1,False),(4*1024*1024,True)):
            budget=Budget(Limits(metadata=limit))
            with patch('configuration_host.execution_platform.run_process',return_value=({'status':'passed'},b'out',b'err')) as run:
                if passes:self.assertEqual(process([],Path('/'),{},Path('/unused'),1,budget),{'status':'passed'})
                else:
                    with self.assertRaises(CaptureError):process([],Path('/'),{},Path('/unused'),1,budget)
                self.assertEqual(run.call_count,int(passes));self.assertEqual(budget.retained,0)



if __name__=='__main__':unittest.main()
