"""Exact selected inspector arguments and supplemental executable invocations."""
from types import SimpleNamespace
import unittest
from configuration_host.bounds import Budget, CaptureError
from configuration_host.macos import MacClosure
from configuration_host.macos_stage import MacStage
from configuration_host.macos_observations import Observations
from configuration_host.macho import LoadedImage, ProcessImages
from test_configuration_macho import FIXTURE


class MacWiringTests(unittest.TestCase):
    def shell(self):
        c = MacClosure.__new__(MacClosure)
        c.budget = Budget(); c.inspector = 'selected/dyld_info'
        c.observations = Observations(c.budget)
        c.driver = SimpleNamespace(environment={})
        c.stages = [MacStage(c, c.driver)]
        c.inputs = SimpleNamespace(physical=('/selected/clang','/usr/lib/dyld'))
        c.cache = SimpleNamespace(membership=lambda path: path.startswith('/usr/lib/'))
        return c

    def test_inspector_requests_selected_slice_and_explicit_rpaths(self):
        for key, architecture in [('clang','arm64'),('system','arm64e'),('dyld','arm64e')]:
            c = self.shell(); row = FIXTURE[key]; calls = []
            c.inputs.physical = (row['path'],) if key != 'system' else ()
            def run(args):
                calls.append(args)
                return SimpleNamespace(stdout=row['inspection'].encode(),stderr=b'')
            c._run = run
            info = c._describe(row['path'])
            self.assertEqual(calls, [('/selected/dyld_info','-arch',architecture,'-platform','-linked_dylibs','-uuid','-rpaths',row['path'])])
            self.assertEqual(info.path, row['path'])

    def test_tools_bind_complete_supplemental_roots_to_clang(self):
        c = self.shell(); c.driver = SimpleNamespace(entry='selected/clang')
        c.linker='selected/ld'; c.tapi='selected/tapi'; c.lto='selected/libLTO.dylib'
        calls=[]
        c.executable=lambda args, **kwargs: calls.append((args,kwargs))
        c.tools()
        self.assertEqual(calls[0], (('/selected/clang','--version'),{'supplemental':('/selected/libLTO.dylib','/usr/lib/dyld'),'replay':True}))
        self.assertEqual(calls[3][0], ('/selected/dyld_info','-arch','arm64','-uuid','/selected/clang'))
        self.assertTrue(all(not kwargs['supplemental'] for _,kwargs in calls[1:]))

    def test_replay_rejects_changed_process_mapping(self):
        from configuration_host.macho import loader_trace
        row=FIXTURE['clang']; c=self.shell(); calls=[]
        c.inputs=SimpleNamespace(replay=lambda: calls.append('inputs'))
        c.invocations=[(c.stages[0],(row['path'],'--version'),(),loader_trace(row['trace'].encode(),c.budget))]
        c.stages[0]._run=lambda args,traced: SimpleNamespace(stderr=row['trace'].encode())
        c.replay(); self.assertEqual(calls,['inputs','inputs'])
        c.stages[0]._run=lambda args,traced: SimpleNamespace(stderr=row['trace'].replace(row['path'],row['path']+'-changed').encode())
        with self.assertRaisesRegex(CaptureError,'image map changed'): c.replay()


    def test_bound_link_inputs_are_verified_with_each_probe(self):
        c = self.shell(); calls = []
        c.driver = SimpleNamespace(_verify=lambda: calls.append('driver'))
        c.inputs.generated = {}
        c.stages[0].driver = c.driver
        c.stages[0].link_inputs = SimpleNamespace(verify=lambda: calls.append('inputs'))
        c.cache.verify = lambda: calls.append('cache')
        c._verify()
        self.assertEqual(calls, ['driver', 'inputs', 'cache'])


if __name__ == '__main__': unittest.main()
