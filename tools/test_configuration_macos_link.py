"""Pinned Apple object/runtime and SDK archive-member trace joins."""
from contextlib import ExitStack
from pathlib import Path
from types import SimpleNamespace
import tempfile
import unittest
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.driver import Binding
from configuration_host.inventory import Root
from configuration_host.macos_link import LinkInputs


class Fixture:
    def __init__(self, limits=None):
        self.stack = ExitStack()
        self.base = Path(self.stack.enter_context(tempfile.TemporaryDirectory(prefix='rava link (é)-'))).resolve()
        self.budget = Budget(limits)
        for name in ('private','SDK','resource','tool'):
            (self.base/name).mkdir()
        for name in ('private/module.o','private/runtime.a','SDK/lib.tbd','resource/support.a','tool/unbound.a'):
            (self.base/name).write_bytes(b'input bytes')
        (self.base/'SDK/alias.tbd').symlink_to('lib.tbd')
        self.roots = {name:self.stack.enter_context(Root(self.base/name,self.budget)) for name in ('private','SDK','resource','tool')}
        for name, file in (('SDK','lib.tbd'),('resource','support.a'),('tool','unbound.a')):
            self.roots[name].capture_file(file)
        self.driver = SimpleNamespace(probes=SimpleNamespace(budget=self.budget),
            slots={'object':str(self.base/'private/module.o'),'runtime':str(self.base/'private/runtime.a')},
            bindings=(Binding(self.roots['SDK'],'sysroot'),Binding(self.roots['resource'],'resource'),Binding(self.roots['tool'],'tool')))
        self.inputs = LinkInputs(self.driver,self.roots['private'],self.roots['private'])
    def close(self): self.stack.close()
    def rows(self, *tail):
        return ('\n'.join((self.driver.slots['object'],self.driver.slots['runtime']+'(helper.o)',*tail))+'\n').encode()


class LinkTests(unittest.TestCase):
    def setUp(self): self.f=Fixture()
    def tearDown(self): self.f.close()

    def test_exact_paths_members_aliases_and_order(self):
        f=self.f
        result=f.inputs.trace(f.rows(str(f.base/'SDK/alias.tbd'),str(f.base/'resource/support.a')+'(a.o)',str(f.base/'resource/support.a')+'(b.o)'))
        self.assertTrue(result.runtime_observed)
        self.assertEqual([(r.slot,r.path,r.member) for r in result.rows],
                         [('object','module.o',None),('runtime','runtime.a','helper.o'),(None,'lib.tbd',None),(None,'support.a','a.o'),(None,'support.a','b.o')])
        self.assertEqual(f.roots['SDK'].aliases['alias.tbd']['target'],'lib.tbd')

    def test_direct_runtime_and_distinct_member_rows_compose(self):
        f=self.f
        result=f.inputs.trace(f.rows(f.driver.slots['runtime'],f.driver.slots['runtime']+'(another.o)'))
        self.assertEqual([r.member for r in result.rows if r.slot=='runtime'],['helper.o',None,'another.o'])

    def test_required_inputs_and_explicit_empty_runtime_probe(self):
        f=self.f; obj=f.driver.slots['object']; runtime=f.driver.slots['runtime']
        for raw in ((obj+'\n').encode(),(runtime+'\n').encode()):
            with self.assertRaisesRegex(CaptureError,'omits'): f.inputs.trace(raw)
        self.assertFalse(f.inputs.trace((obj+'\n').encode(),require_runtime=False).runtime_observed)

    def test_only_existing_files_in_selected_data_roles_join(self):
        f=self.f; (f.base/'SDK/unknown.tbd').write_bytes(b'unknown')
        for value in (str(f.base/'SDK/unknown.tbd'),str(f.base/'tool/unbound.a'),str(f.base/'private/wrong.o')):
            with self.assertRaises(CaptureError): f.inputs.trace(f.rows(value))
        self.assertNotIn('unknown.tbd',f.roots['SDK'].files)

    def test_equal_root_authority_is_ambiguous(self):
        f=self.f
        with Root(f.base/'SDK',f.budget) as other:
            other.capture_file('lib.tbd')
            f.driver.bindings += (Binding(other,'resource'),)
            with self.assertRaisesRegex(CaptureError,'ambiguous'): f.inputs.trace(f.rows(str(f.base/'SDK/lib.tbd')))

    def test_longest_root_binding_wins(self):
        f=self.f
        with Root(f.base,f.budget) as broad:
            f.driver.bindings += (Binding(broad,'library'),)
            result=f.inputs.trace(f.rows(str(f.base/'SDK/lib.tbd')))
            self.assertIs(result.rows[-1].root,f.roots['SDK'])

    def test_malformed_members_duplicate_rows_and_utf8(self):
        f=self.f; runtime=f.driver.slots['runtime']
        for value in (runtime+'()',runtime+'(../bad)',runtime+'(nested(o))',runtime+'('+'x'*4097+')',f.driver.slots['object']):
            with self.assertRaises(CaptureError): f.inputs.trace(f.rows(value))
        for raw in (b'\xff\n',f.rows() + b'\n',f.rows() + b'/bad\x00\n',b'x'*(1024*1024+1)):
            with self.assertRaises(CaptureError): f.inputs.trace(raw)

    def test_pinned_input_replacement_rejects(self):
        f=self.f; target=Path(f.driver.slots['runtime']); replacement=target.with_suffix('.replacement')
        replacement.write_bytes(target.read_bytes()); replacement.replace(target)
        with self.assertRaises(CaptureError): f.inputs.trace(f.rows())

    def test_exact_metadata_and_one_byte_short(self):
        # Fresh identical roots have different temporary names; their fixed-size
        # suffix keeps the admitted path lengths and metadata peak identical.
        def run(maximum=None):
            f=Fixture(Limits(metadata=maximum) if maximum else None)
            try:
                f.inputs.trace(f.rows(str(f.base/'SDK/alias.tbd')))
                return f.budget.peak
            finally: f.close()
        peak=run()
        self.assertEqual(run(peak),peak)
        with self.assertRaisesRegex(CaptureError,'metadata'): run(peak-1)


if __name__ == '__main__': unittest.main()
