"""Shared Apple image ownership keeps each qualification stage's authority."""
from types import SimpleNamespace as NS
import unittest
from unittest.mock import patch
from configuration_host.bounds import Budget, CaptureError
from configuration_host.driver import Binding, CapturedDriver
from configuration_host.macos import MacClosure
from configuration_host.macos_stage import MacStage, COMPARE_BYTES, STAGE_BYTES, equal
from configuration_host.macos_observations import Observations
from configuration_host.probe import Result
from test_configuration_macho import FIXTURE


class StageTests(unittest.TestCase):
    def setUp(self):
        self.owner = c = MacClosure.__new__(MacClosure)
        c.budget = Budget(); self.calls = []
        self.path = FIXTURE['clang']['path']
        c.tool = NS(canonical='/',files={self.path[1:]:{'executable':True}})
        c.sdk = object(); resource = object()
        def probe(args, environment):
            self.calls.append((args,dict(environment)))
            return Result(args,tuple(environment.items()),'/',0,None,1,b'',FIXTURE['clang']['trace'].encode())
        c.probes = NS(budget=c.budget,run=probe)
        c.driver = NS(probes=c.probes, tool=c.tool,sdk=c.sdk,resource=resource,
                      entry=self.path[1:],linker=None,target='aarch64-apple-darwin',
                      profile='development',bindings=(Binding(c.tool,'tool'),Binding(c.sdk,'sysroot'),Binding(resource,'resource')),
                      _verify=lambda: None)
        c.cache = NS(verify=lambda: None)
        c.inputs = NS(generated={},select=lambda path: NS(path=path,cached=False),replay=lambda: None)
        self.contexts=[]; c.graph=NS(context=lambda *args: self.contexts.append(args))
        c.observations=Observations(c.budget); c.invocations=[]
        self.paths(c.driver,0)
        c.stages=[MacStage(c,c.driver)]
        self.initial = self.capture(c.driver)

    def paths(self,driver,index):
        prefix=f'/private/stage-{index}'
        driver.slots={key:prefix+'/'+name for key,name in [('source','module.ll'),('object','module.o'),('output','application')]}
        driver.slots['runtime']='/release/runtime.a'
        driver.private={key:prefix+'/'+key for key in ('home','temporary','tools')}
        driver.environment={'HOME':driver.private['home'],'TMPDIR':driver.private['temporary'],'PATH':driver.private['tools'],'LANG':'C'}

    def capture(self,driver):
        return CapturedDriver(driver,{'version':1,'compile':{'arguments':[{'slot':'source'},{'inventory_path':{'inventory':self.owner.tool,'path':'clang'}}]}},('libA.tbd',),())

    def next(self,index=1):
        driver=NS(**vars(self.owner.driver)); self.paths(driver,index)
        return self.capture(driver)

    def start(self):
        return self.owner.stage(self.initial)

    def test_initial_capture_and_repeated_binding_keep_one_owner(self):
        with self.assertRaisesRegex(CaptureError,'initial captured'):
            self.owner.stage(self.next())
        first=self.start(); second=self.owner.stage(self.next())
        self.assertIs(first,self.owner.stage(self.initial))
        self.assertIs(first.owner.graph,second.owner.graph)
        self.assertIs(first.owner.observations,second.owner.observations)
        with self.assertRaisesRegex(CaptureError,'different captured plan'):
            self.owner.stage(self.capture(self.owner.driver))
        self.assertEqual(len(self.owner.stages),2)

    def test_host_settings_and_seed_substitution_reject_before_retaining(self):
        self.start()
        mutations=[lambda c:setattr(c.driver,'profile','release'),
                   lambda c:setattr(c.driver,'probes',NS(budget=self.owner.budget)),
                   lambda c:setattr(c.driver,'tool',NS()),
                   lambda c:setattr(c.driver,'bindings',tuple(reversed(c.driver.bindings))),
                   lambda c:c.settings['compile']['arguments'].append({'literal':'-O3'})]
        for mutate in mutations:
            candidate=self.next(); mutate(candidate); before=self.owner.budget.retained
            with self.subTest(mutate=mutate),self.assertRaises(CaptureError): self.owner.stage(candidate)
            self.assertEqual(self.owner.budget.retained,before)
            self.assertEqual(len(self.owner.stages),1)
        candidate=self.next()
        with self.assertRaisesRegex(CaptureError,'seeds differ'):
            self.owner.stage(CapturedDriver(candidate.driver,candidate.settings,('other.tbd',)))

    def test_equal_and_ancestor_private_paths_reject(self):
        self.start()
        for value in (self.owner.driver.slots['output'],
                      self.owner.driver.private['home']+'/program',
                      '/private'):
            candidate=self.next(); candidate.driver.slots['output']=value
            with self.subTest(path=value),self.assertRaisesRegex(CaptureError,'disjoint'):
                self.owner.stage(candidate)
        self.owner.stage(self.next()) # The exact shared runtime slot is accepted.

    def test_stages_preserve_execution_and_replay_environments_in_capture_order(self):
        first=self.start(); second=self.owner.stage(self.next())
        for stage in (first,second,first):
            stage.executable((self.path,'--version'),replay=True)
        self.assertEqual(len(self.contexts),3)
        self.assertEqual(len(self.owner.observations.values),1)
        self.assertEqual([env['HOME'] for _,env in self.calls],
                         [first.driver.private['home'],second.driver.private['home'],first.driver.private['home']])
        self.owner.replay()
        self.assertEqual(self.calls[:3],self.calls[3:])

    def test_earlier_stage_input_change_blocks_later_probe(self):
        first=self.start(); second=self.owner.stage(self.next())
        def changed(): raise CaptureError('earlier input changed')
        first.link_inputs=NS(verify=changed)
        with self.assertRaisesRegex(CaptureError,'earlier input changed'):
            second.executable((self.path,'--version'))
        self.assertEqual(self.calls,[])

    def test_link_receipts_and_generated_roots_stay_with_their_stage(self):
        first=self.start(); second=self.owner.stage(self.next())
        observed=[]
        def link(driver,object_root,runtime_root):
            return NS(verify=lambda: observed.append((driver,object_root,runtime_root)),
                      trace=lambda raw,require_runtime: (driver,raw,require_runtime))
        roots=[NS(verify=lambda content: observed.append(('generated',0))),
               NS(verify=lambda content: observed.append(('generated',1)))]
        self.owner.inputs.generated_file=lambda root,path: self.owner.inputs.generated.__setitem__(path,root)
        with patch('configuration_host.macos_stage.LinkInputs',side_effect=link):
            first.bind_link_inputs(roots[0],'shared runtime')
            second.bind_link_inputs(roots[1],'shared runtime')
        self.assertIs(first.link_trace(b'first')[0],first.driver)
        self.assertIs(second.link_trace(b'second')[0],second.driver)
        for stage,root in zip((first,second),roots):
            stage.executable=lambda args: args
            self.assertEqual(stage.program(root),(stage.driver.slots['output'],))
        self.owner._verify()
        self.assertEqual([row[0] for row in observed[:2]],[first.driver,second.driver])
        self.assertEqual(observed[2:],[('generated',0),('generated',1)])
        self.assertEqual(len(self.owner.inputs.generated),2)
        with self.assertRaisesRegex(CaptureError,'already bound'):
            first.bind_link_inputs(roots[0],'shared runtime')

    def test_stage_limit_and_exact_metadata_overlap(self):
        self.start()
        before=self.owner.budget.retained
        candidate=self.next()
        self.owner.budget.limits.metadata=before+COMPARE_BYTES+STAGE_BYTES-1
        with self.assertRaisesRegex(CaptureError,'metadata limit'): self.owner.stage(candidate)
        self.assertEqual(self.owner.budget.retained,before)
        self.assertEqual(len(self.owner.stages),1)
        self.owner.budget.limits.metadata+=1
        self.owner.stage(candidate)
        self.assertEqual(self.owner.budget.retained,before+STAGE_BYTES)
        self.owner.budget.limits.metadata=64*1024*1024
        for index in range(2,8): self.owner.stage(self.next(index))
        with self.assertRaisesRegex(CaptureError,'stage count'): self.owner.stage(self.next(8))
        self.assertEqual(len(self.owner.stages),8)

    def test_settings_work_is_bounded_and_root_identity_exact(self):
        budget=Budget(); left={'name':'é','root':object(),'items':[1,True,None]}
        self.assertTrue(equal(left,dict(left),budget))
        self.assertGreater(budget.compared,len('é'.encode()))
        self.assertFalse(equal(left,{**left,'root':object()},budget))
        value=0
        for _ in range(18):value=[value]
        with self.assertRaisesRegex(CaptureError,'structural bound'):equal(value,value,budget)


if __name__ == '__main__': unittest.main()
