"""Linux stages retain real private inputs with controlled GNU/ELF probes."""
import os
from pathlib import Path
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from configuration_host.bounds import CaptureError
from configuration_host.inventory import Root
from configuration_host.probe import Result
from configuration_host.qualification_common import HOSTILE, STAGES
from configuration_host.qualification_linux import LinuxQualification
from configuration_host.qualification_evidence import _closure
import test_configuration_qualification_cases as preparation


class LinuxQualificationTests(unittest.TestCase):
    def setUp(self):
        self.fixture=preparation.CasesTests('test_fixed_sources_and_outputs_are_retained_before_native_comparison')
        self.fixture.setUp(); self.addCleanup(self.fixture.doCleanups)
        f=self.fixture;f.base['target']='aarch64-unknown-linux-gnu'
        self.events=[]; self.change=None
        self.roots={}
        for key,_ in STAGES:
            directory=f.directory/(key+'-δ' if key=='relocation' else key);directory.mkdir()
            self.roots[key]=f.stack.enter_context(Root(directory,f.budget))
        self.tool=f.stack.enter_context(Root(f.directory/'helper',f.budget))
        self.entries={key:key for key in ('cc','ld','inspector','loader')}
        original_prepare=preparation.Inputs.prepare
        def prepare(inputs,case,stage,environment):
            f.reference_stdout=case.expected
            return original_prepare(inputs,case,stage,environment)
        f.stack.enter_context(patch.object(preparation.Inputs,'prepare',prepare))
        outer=self
        class FakeDriver:
            def __init__(self,bindings,tool,entry,sdk,resource,target,profile,slots,private,probes,linker):
                self.bindings,self.tool,self.sdk,self.resource=bindings,tool,sdk,resource
                self.entry,self.linker,self.target,self.profile=entry,linker,target,profile
                self.slots,self.private,self.probes=slots,private,probes
                self.environment={'HOME':private['home'],'PATH':private['tools'],'TMPDIR':private['temporary'],'LANG':'C'}
            def capture(self):
                outer.events.append(('capture',self.slots['object']))
                assert Path(self.slots['object']).read_bytes()==b''
                settings={'driver_commands':[{}, {'commands':[{'executable':'ld','arguments':[]}]}]}
                seeds=()
                if outer.runner.captures:
                    if outer.change=='settings':settings['extra']=True
                    if outer.change=='seeds':seeds=('different',)
                    if outer.change=='host':self.entry='substitution'
                return SimpleNamespace(driver=self,settings=settings,sdk_seeds=(),link_seeds=seeds)
            def _argv(self):
                return ('/cc','compile',self.slots['source'],self.slots['object']),('/cc','link',self.slots['object'],self.slots['runtime'],self.slots['output'])
            def _expand(self,args):
                outer.events.append(('actual-link',self.slots['object']))
                assert Path(self.slots['object']).read_bytes()==b'object'
                return (args,)
            def _mapped(self,args):return {'executable':'changed' if outer.change=='actual-link' else 'ld','arguments':[]}
        class Closure:
            def __init__(self,driver,inspector,loader):
                self.driver=driver;self.files=[SimpleNamespace(kind='script')];self.edges=[];self.contexts=[]
            def tools(self):outer.events.append(('tools',self.driver.environment['HOME']));return self
            def link_inputs(self,capture):outer.events.append(('inputs',self.driver.environment['HOME']));return self
            def _verify(self):pass
            def link_trace(self,raw):
                outer.events.append(('trace',self.driver.slots['object']))
                if set(raw.decode().splitlines())!={self.driver.slots['object'],self.driver.slots['runtime']}:
                    raise CaptureError('native link trace omits a private input')
                return ()
            def executable(self,root,name,dependency_root):
                assert dependency_root is outer.tool
                assert root.files[name]['executable']
                self.contexts.append(root.canonical);outer.events.append(('elf',root.canonical))
            def replay(self):outer.events.append(('replay',self.driver.environment['HOME']))
            def namespace_inventory(self):return outer.tool.record('aarch64-unknown-linux-gnu','loader')
            def depth(self):return 1
        original_execute=f.probes._execute
        def execute(argv,env,timeout,maximum):
            stdout=b''
            if argv[0]=='/cc':
                if argv[1]=='compile':
                    outer.events.append(('compile',argv[-1]));assert not Path(argv[-1]).exists()
                    Path(argv[-1]).write_bytes(b'object')
                    if outer.change=='earlier' and outer.runner.results:
                        (Path(outer.roots['exact'].canonical)/'case.rava').write_bytes(b'changed')
                else:
                    outer.events.append(('link',argv[-2]))
                    Path(argv[-2]).write_bytes(b'program');Path(argv[-2]).chmod(0o700)
                    stdout=('\n'.join(argv[2:4])+'\n').encode()
                    if outer.change=='runtime':stdout=(argv[2]+'\n').encode()
            elif argv[0].endswith('/program'):
                root=Path(argv[0]).parent
                key,case=next((key,case) for key,case in STAGES if outer.roots[key].canonical==str(root))
                if key=='environment':assert os.environ['LIBRARY_PATH']==HOSTILE['LIBRARY_PATH']
                outer.events.append(('native',key))
                stdout=b'wrong' if outer.change=='native' else preparation.EXPECTED[case]
            else:
                return original_execute(argv,env,timeout,maximum)
            return Result(argv,env,'/',0,None,1,stdout,b'')
        f.stack.enter_context(patch.object(f.probes,'_execute',execute))
        f.stack.enter_context(patch('configuration_host.qualification_linux.Driver',FakeDriver))
        f.stack.enter_context(patch('configuration_host.qualification_linux.LinuxClosure',Closure))
        self.runner=self.create()

    def create(self):
        f=self.fixture
        return LinuxQualification(f.inputs(),f.fixture,self.roots,(),self.tool,self.tool,self.tool,self.entries,'development')

    def test_five_contexts_keep_private_inputs_environment_and_settlement(self):
        previous=os.environ.get('LIBRARY_PATH')
        self.runner.run()
        self.assertTrue(self.runner.settled)
        self.assertEqual([row.key for row in self.runner.results],[key for key,_ in STAGES])
        self.assertEqual(len({row.stage.driver.environment['HOME'] for row in self.runner.results}),5)
        self.assertEqual(len([event for event in self.events if event[0]=='elf']),5)
        self.assertEqual(len([event for event in self.events if event[0]=='replay']),10)
        self.assertEqual(os.environ.get('LIBRARY_PATH'),previous)
        for row in self.runner.results:
            self.assertTrue(row.link_inputs.runtime_observed)
            self.assertIn('module.o',row.prepared.stage.files)
            self.assertIn('program',row.prepared.stage.files)
            self.assertEqual(len(row.stage.contexts),1)
        details=_closure(self.runner,{'status':'passed'})
        self.assertEqual(details['contexts'],5);self.assertEqual(details['gnu_inputs'],5)
        with self.assertRaisesRegex(CaptureError,'already started'):self.runner.run()

    def test_settings_and_seeds_and_host_substitution_reject(self):
        for change in ('settings','seeds','host'):
            with self.subTest(change=change):
                self.change=change
                self.runner._stage('exact','exact')
                with self.assertRaisesRegex(CaptureError,'differs|differ'):
                    self.runner._stage('unicode','unicode')
                self.assertFalse(self.runner.settled)
            if change!='host':
                self.doCleanups();self.setUp()

    def test_actual_object_plan_change_stops_before_link(self):
        self.change='actual-link'
        with self.assertRaisesRegex(CaptureError,'actual object'):self.runner.run()
        self.assertFalse(any(event[0]=='link' for event in self.events))

    def test_missing_runtime_stops_before_execution(self):
        self.change='runtime'
        with self.assertRaisesRegex(CaptureError,'private input'):self.runner.run()
        self.assertFalse(any(event[0]=='native' for event in self.events))

    def test_native_mismatch_and_earlier_stage_mutation_reject(self):
        self.change='native'
        with self.assertRaisesRegex(CaptureError,'native program'):self.runner.run()
        self.assertFalse(self.runner.settled)
        self.doCleanups();self.setUp();self.change='earlier'
        with self.assertRaisesRegex(CaptureError,'changed'):self.runner.run()
        self.assertEqual(len(self.runner.results),1)
        self.assertFalse(self.runner.settled)

    def test_ascii_relocation_and_overlapping_roots_reject_before_stages(self):
        self.roots['relocation']=self.roots['unicode']
        with self.assertRaisesRegex(CaptureError,'Unicode'):self.create()
        self.roots['relocation']=self.roots['exact']
        directory=Path(self.fixture.directory)/'new-δ';directory.mkdir()
        self.roots['relocation']=self.fixture.stack.enter_context(Root(directory,self.fixture.budget))
        self.roots['unicode']=self.roots['exact']
        with self.assertRaisesRegex(CaptureError,'disjoint'):self.create()
        self.assertFalse(any((Path(root.canonical)/'case.rava').exists() for root in self.roots.values()))


if __name__=='__main__':unittest.main()
