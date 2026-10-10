"""Stage orchestration checks real private files with controlled native probes."""
import os
from pathlib import Path
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from configuration_host.bounds import CaptureError
from configuration_host.inventory import Root
from configuration_host.probe import Result
from configuration_host.qualification_macos import HOSTILE, STAGES, MacQualification, Placeholder, hostile_environment
import test_configuration_qualification_cases as preparation


class MacQualificationTests(unittest.TestCase):
    def setUp(self):
        self.fixture=preparation.CasesTests('test_fixed_sources_and_outputs_are_retained_before_native_comparison')
        self.fixture.setUp();self.addCleanup(self.fixture.doCleanups)
        f=self.fixture
        self.events=[];self.change_link=False;self.bad_native=False;self.change_earlier=False
        self.roots={}
        for key,_ in STAGES:
            directory=f.directory/(key+'-δ' if key=='relocation' else key);directory.mkdir()
            self.roots[key]=f.stack.enter_context(Root(directory,f.budget))
        self.tool=f.stack.enter_context(Root(f.directory/'helper',f.budget))
        self.entries={key:key for key in ('cc','ld','tapi','inspector','lto')}
        original_prepare=preparation.Inputs.prepare
        def prepare(inputs,case,stage,environment):
            f.reference_stdout=case.expected
            return original_prepare(inputs,case,stage,environment)
        f.stack.enter_context(patch.object(preparation.Inputs,'prepare',prepare))
        outer=self
        class FakeDriver:
            def __init__(self,bindings,tool,entry,sdk,resource,target,profile,slots,private,probes):
                self.slots,self.private,self.probes,self.profile=slots,private,probes,profile
                self.environment={'HOME':private['home'],'PATH':private['tools'],'TMPDIR':private['temporary'],'LANG':'C'}
            def capture(self):
                outer.events.append(('capture',self.slots['object']))
                if Path(self.slots['object']).read_bytes()!=b'':raise AssertionError('preprobe placeholder is absent')
                command={'executable':'ld','arguments':[]}
                self.captured=SimpleNamespace(driver=self,settings={'driver_commands':[{}, {'commands':[command]}]},sdk_seeds=())
                return self.captured
            def _argv(self,frameworks):
                return ('/cc','compile',self.slots['source'],self.slots['object']),('/cc','link',self.slots['object'],self.slots['runtime'],self.slots['output'])
            def _expand(self,args):
                outer.events.append(('actual-link',self.slots['object']))
                if Path(self.slots['object']).read_bytes()!=b'object':raise AssertionError('actual object not present')
                return (args,)
            def _mapped(self,args):return {'executable':'changed' if outer.change_link else 'ld','arguments':[]}
        class Stage:
            def __init__(self,driver):self.driver=driver
            def executable(self,args,helpers=(),replay=False):
                if args[1]=='compile':
                    outer.events.append(('compile',args[-1]));Path(args[-1]).write_bytes(b'object');out=b''
                elif args[1]=='link':
                    outer.events.append(('link',args[-2]));Path(args[-2]).write_bytes(b'program');out=b'inputs'
                else:out=b'stub'
                if outer.change_earlier and args[1]=='compile' and len(outer.runner.results):
                    (Path(outer.roots['exact'].canonical)/'case.rava').write_bytes(b'changed')
                return Result(tuple(args),tuple(sorted(self.driver.environment.items())),'/',0,None,1,out,b'trace')
            def bind_link_inputs(self,root,runtime):
                root.capture_file('module.o');runtime.capture_file('bin/librava_runtime.a')
            def link_trace(self,raw,require_runtime):
                outer.events.append(('trace',require_runtime))
                return SimpleNamespace(rows=(),runtime_observed=require_runtime)
            def program(self,root):
                root.capture_file('program')
                case=next(case for key,case in STAGES if outer.roots[key] is root)
                output=b'wrong' if outer.bad_native else preparation.EXPECTED[case]
                if case=='collections' and root is outer.roots['environment']:
                    outer.assertEqual({key:os.environ.get(key) for key in HOSTILE},HOSTILE)
                    outer.assertNotEqual(self.driver.environment['HOME'],HOSTILE['HOME'])
                return Result((self.driver.slots['output'],),tuple(sorted(self.driver.environment.items())),'/',0,None,1,output,b'trace')
        class Closure:
            def __init__(self,driver,*args):self.inputs=SimpleNamespace(replay=lambda:outer.events.append(('images-replay',None)))
            def tools(self):outer.events.append(('tools',None));return self
            def stage(self,capture):return Stage(capture.driver)
            def _verify(self):outer.events.append(('host-verify',None))
            def replay(self):outer.events.append(('probe-replay',None))
            def namespace_inventory(self):return {'files':[],'aliases':[],'searches':[]}
            def prerequisite_names(self):return (('/cache/image',),())
        f.stack.enter_context(patch('configuration_host.qualification_macos.Driver',FakeDriver))
        f.stack.enter_context(patch('configuration_host.qualification_macos.MacClosure',Closure))
        f.stack.enter_context(patch('configuration_host.qualification_macos.sdk_closure',lambda *args:SimpleNamespace(files=(),depth=1)))
        self.runner=MacQualification(f.inputs(),f.fixture,self.roots,(),self.tool,self.tool,self.tool,
                                     self.entries,object(),'development')

    def test_five_stages_join_actual_objects_runtime_and_expected_outputs(self):
        original={key:os.environ.get(key) for key in HOSTILE}
        result=self.runner.run()
        self.assertTrue(result.settled)
        self.assertEqual([row.key for row in result.results],[key for key,_ in STAGES])
        self.assertEqual(sum(event[0]=='tools' for event in self.events),1)
        for key,_ in STAGES:
            object_path=str(Path(self.roots[key].canonical)/'module.o')
            self.assertLess(self.events.index(('capture',object_path)),self.events.index(('compile',object_path)))
            self.assertLess(self.events.index(('compile',object_path)),self.events.index(('actual-link',object_path)))
        self.assertEqual(sum(event==('trace',True) for event in self.events),5)
        self.assertEqual({key:os.environ.get(key) for key in HOSTILE},original)
        with self.assertRaisesRegex(CaptureError,'already started'):result.run()

    def test_ascii_relocation_root_rejects_before_any_stage_starts(self):
        roots={**self.roots,'relocation':self.fixture.roots['stage']}
        with self.assertRaisesRegex(CaptureError,'Unicode stage pathname'):
            MacQualification(self.runner.inputs,self.fixture.fixture,roots,(),self.tool,self.tool,self.tool,
                             self.entries,object(),'development')
        self.assertEqual(self.events,[])
        self.assertFalse((Path(roots['exact'].canonical)/'home').exists())

    def test_changed_actual_link_plan_stops_before_link_and_preserves_object(self):
        self.change_link=True
        with self.assertRaisesRegex(CaptureError,'link expansion'):self.runner.run()
        self.assertFalse(self.runner.settled)
        self.assertFalse(any(event[0]=='link' for event in self.events))
        self.assertEqual((Path(self.roots['exact'].canonical)/'module.o').read_bytes(),b'object')

    def test_native_mismatch_stops_before_later_stages(self):
        self.bad_native=True
        with self.assertRaisesRegex(CaptureError,'native output'):self.runner.run()
        self.assertFalse(self.runner.settled)
        self.assertEqual(self.runner.results,[])

    def test_earlier_stage_source_change_rejects_during_later_stage(self):
        self.change_earlier=True
        with self.assertRaisesRegex(CaptureError,'changed'):self.runner.run()
        self.assertEqual(len(self.runner.results),1)
        self.assertFalse(self.runner.settled)

    def test_placeholder_refuses_replacement_without_removing_it(self):
        root=self.roots['exact'];placeholder=Placeholder(root)
        try:
            target=Path(root.canonical)/'module.o';target.unlink();target.write_bytes(b'replacement')
            with self.assertRaisesRegex(CaptureError,'placeholder changed'):placeholder.remove()
            self.assertEqual(target.read_bytes(),b'replacement')
        finally:placeholder.close()

    def test_parent_environment_restores_on_failure(self):
        original={key:os.environ.get(key) for key in HOSTILE}
        with self.assertRaisesRegex(RuntimeError,'failure'):
            with hostile_environment(self.fixture.budget):
                self.assertEqual({key:os.environ.get(key) for key in HOSTILE},HOSTILE)
                raise RuntimeError('failure')
        self.assertEqual({key:os.environ.get(key) for key in HOSTILE},original)

    def test_parent_environment_preserves_raw_bytes_and_bounds_restoration(self):
        original=os.environb.get(b'LIBRARY_PATH')
        try:
            os.environb[b'LIBRARY_PATH']=b'inherited-\xff'
            with hostile_environment(self.fixture.budget):
                self.assertEqual(os.environ['LIBRARY_PATH'],HOSTILE['LIBRARY_PATH'])
            self.assertEqual(os.environb[b'LIBRARY_PATH'],b'inherited-\xff')
            os.environb[b'LIBRARY_PATH']=b'x'*4097
            with self.assertRaisesRegex(CaptureError,'restoration value'):
                with hostile_environment(self.fixture.budget):self.fail('oversized restoration entered')
            self.assertEqual(os.environb[b'LIBRARY_PATH'],b'x'*4097)
        finally:
            if original is None:os.environb.pop(b'LIBRARY_PATH',None)
            else:os.environb[b'LIBRARY_PATH']=original


if __name__=='__main__':unittest.main()
