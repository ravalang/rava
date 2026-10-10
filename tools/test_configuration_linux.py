"""Loader context authority, GNU scripts and changed native inputs."""
from pathlib import Path
from types import SimpleNamespace
import json
import re
import tempfile
import unittest
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.inventory import Root
from configuration_host.linux import LinuxClosure
from configuration_host.probe import Result
from test_configuration_elf import FIXTURE


def elf(needed=(), soname=None):
    text = FIXTURE['loader']['readelf']
    text = text[:text.index('Dynamic section at')]
    rows = [f' 0x0000000000000001 (NEEDED) Shared library: [{name}]' for name in needed]
    if soname: rows.append(f' 0x000000000000000e (SONAME) Library soname: [{soname}]')
    rows.append(' 0x0000000000000000 (NULL) 0x0')
    return text + f'Dynamic section at offset 0x1 contains {len(rows)} entries:\n  Tag        Type                         Name/Value\n' + '\n'.join(rows) + '\n'


class Fixture:
    def __init__(self, directory, limits=None):
        self.p = Path(directory).resolve(); self.budget = Budget(limits)
        self.tool = Root(self.p, self.budget); self.sdk = self.tool
        self.outputs, self.maps = {}, {}
        self.foreign_policy = None
        self.foreign_loader = None
        for name in ('bin/main', 'bin/ld', 'bin/readelf', 'lib/loader'):
            self.put(name, b'\x7fELFexample', elf())
        self.put('bin/main', b'\x7fELFexample', elf(('liba.so',)))
        self.put('lib/liba.so', b'\x7fELFexample', elf(('libb.so',), 'liba.so'))
        self.put('lib/libb.so', b'\x7fELFexample', elf((), 'libb.so'))
        self.maps[str(self.p/'bin/main')] = ''.join(f'{name} => {self.p}/lib/{name} (0x1)\n' for name in ('liba.so','libb.so'))
        self.driver = SimpleNamespace(tool=self.tool,sdk=self.sdk,probes=self,entry='bin/main',linker='bin/ld',target='aarch64-unknown-linux-gnu',environment={},_verify=lambda: self.tool.verify(False))
        self.results=[]
    def put(self,name,data,description=None):
        target=self.p/name; target.parent.mkdir(parents=True,exist_ok=True);target.write_bytes(data);target.chmod(0o755)
        if description: self.outputs[str(target)] = description.encode()
        return name
    def run(self,arguments,environment):
        if arguments[1]=='-W': raw=self.outputs[arguments[-1]]
        elif arguments[1]=='--list': raw=self.maps[arguments[-1]].encode()
        elif arguments[1]=='--list-diagnostics':
            raw=FIXTURE['loader']['diagnostics'].replace('path.sysconfdir="/etc"', 'path.sysconfdir='+json.dumps(self.foreign_policy or str(self.p/'etc'))).replace('path.rtld="/lib/ld-linux-aarch64.so.1"', 'path.rtld='+json.dumps(self.foreign_loader or str(self.p/'lib/loader'))).encode()
        else: raw=b'selected tool\n'
        result=Result(tuple(arguments),(), '/',0,None,0,raw,b'');self.results.append(result);return result
    def closure(self):
        for name in ('bin/main','bin/ld','bin/readelf','lib/loader'): self.tool.capture_file(name)
        return LinuxClosure(self.driver,'bin/readelf','lib/loader')
    def capture(self,seeds):
        return SimpleNamespace(settings={'driver_commands':[{}, {'commands':[{'arguments':[{'inventory_directory':{'inventory':self.sdk,'path':'lib','role':'library-search'}}]}]}]},link_seeds=tuple({'inventory':self.sdk,'path':name} for name in seeds))
    def close(self): self.tool.close()


class LinuxClosureTests(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory();self.f=Fixture(self.temp.name)
    def tearDown(self):self.f.close();self.temp.cleanup()

    def test_transitive_dependency_uses_original_executable_context(self):
        c=self.f.closure().tools(); c.replay()
        self.assertEqual(c.depth(),3)
        self.assertTrue(any(n.path=='lib/libb.so' for n in c.files))
        queries=[r.arguments[-1] for r in self.f.results if r.arguments[1]=='--list']
        self.assertEqual(queries,[str(self.f.p/'bin/main')]*2)
        self.assertEqual(len(c.contexts),4)

    def test_missing_transitive_needed_and_changed_mapping_fail(self):
        key=str(self.f.p/'bin/main');self.f.maps[key]=self.f.maps[key].splitlines()[0]+'\n'
        with self.assertRaisesRegex(CaptureError,'NEEDED'):self.f.closure().tools()
        self.f.maps[key]+=f'libb.so => {self.f.p}/lib/libb.so (0x1)\n'
        c=self.f.closure().tools()
        self.f.maps[key]=self.f.maps[key].replace('(0x1)','(0x2)');c.replay()
        self.f.maps[key]=self.f.maps[key].replace('libb.so =>','libc.so =>')
        with self.assertRaisesRegex(CaptureError,'resolution changed'):c.replay()

    def test_preload_presence_and_later_appearance_fail(self):
        self.f.put('etc/ld.so.preload',b'/tmp/foreign.so')
        with self.assertRaisesRegex(CaptureError,'absent loader preload'):self.f.closure().tools()

    def test_observed_loader_policy_must_match_captured_locations(self):
        self.f.foreign_policy='/etc'
        with self.assertRaisesRegex(CaptureError,'policy directory'):
            self.f.closure().tools()
        self.f.foreign_policy=None;self.f.foreign_loader=str(self.f.p/'bin/ld')
        with self.assertRaisesRegex(CaptureError,'policy interpreter'):
            self.f.closure().tools()

    def test_policy_absence_is_sealed(self):
        c=self.f.closure().tools();self.f.put('etc/ld.so.cache',b'cache')
        with self.assertRaises(CaptureError):c.replay()

    def test_gnu_nested_as_needed_archive_and_missing_candidates(self):
        self.f.put('lib/start',b'GROUP ( liba.a AS_NEEDED ( -lb ) )')
        self.f.put('lib/liba.a',b'!<arch>\n');self.f.put('lib/libb.a',b'!<arch>\n')
        c=self.f.closure().link_inputs(self.f.capture(('lib/start',)))
        self.assertEqual(c.depth(),2)
        self.assertEqual({n.kind for n in c.files},{'script','archive','elf'})
        self.f.put('lib/missing',b'INPUT ( -lmissing )')
        with self.assertRaisesRegex(CaptureError,'no captured candidate'):
            c.link_inputs(self.f.capture(('lib/missing',)))

    def test_thin_archive_refused(self):
        self.f.put('lib/thin.a',b'!<thin>\n')
        with self.assertRaisesRegex(CaptureError,'thin archives'):
            self.f.closure().link_inputs(self.f.capture(('lib/thin.a',)))

    def test_script_cycle_depth_is_bounded(self):
        for i in range(65): self.f.put(f'lib/a{i}',f'INPUT ( a{(i+1)%65} )'.encode())
        with self.assertRaisesRegex(CaptureError,'depth exceeds'):
            self.f.closure().link_inputs(self.f.capture(('lib/a0',)))

    def test_absolute_loader_row_cannot_substitute_another_file(self):
        key=str(self.f.p/'bin/main')
        self.f.maps[key]+=f'{self.f.p}/lib/loader => {self.f.p}/lib/libb.so (0x1)\n'
        with self.assertRaisesRegex(CaptureError,'selected interpreter'):
            self.f.closure().tools()

    def test_complete_closure_exact_peak_and_one_short(self):
        c=self.f.closure().tools(); c.namespace_inventory()
        peak=self.f.budget.peak
        self.f.close()
        self.f=Fixture(self.temp.name,Limits(metadata=peak))
        self.f.closure().tools().namespace_inventory()
        self.f.close()
        self.f=Fixture(self.temp.name,Limits(metadata=peak-1))
        with self.assertRaisesRegex(CaptureError,'metadata'):
            self.f.closure().tools().namespace_inventory()

    def test_trace_joins_only_captured_inputs_and_both_private_slots(self):
        self.f.driver.slots={'object':'/private/module.o','runtime':'/private/runtime.a'}
        self.f.driver.bindings=[SimpleNamespace(root=self.f.sdk,role='sysroot')]
        c=self.f.closure().tools()
        trace=f'/private/module.o\n/private/runtime.a\n{self.f.p}/lib/libb.so\n'.encode()
        self.assertEqual(len(c.link_trace(trace)),1)
        for malformed in (trace.replace(b'/private/runtime.a\n',b''),trace+b'/private/module.o\n',trace.replace(b'libb.so',b'unseen.so')):
            with self.assertRaises((CaptureError,FileNotFoundError)):
                c.link_trace(malformed)

if __name__=='__main__':unittest.main()
