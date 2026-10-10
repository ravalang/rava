"""Real captured driver plans compose with derived native prerequisite roles."""
from pathlib import Path
from types import SimpleNamespace as Record
import tempfile
import unittest
from unittest.mock import patch

from configuration_host.bounds import CaptureError
from configuration_host.catalog_publication import PHYSICAL
from configuration_host.qualification_compose import compose, role_records
from test_configuration_catalog_assembly import base_inputs, outcomes
from test_configuration_driver import Fixture


class CompositionTests(unittest.TestCase):
    def fixture(self,linux=False):
        temporary=tempfile.TemporaryDirectory();self.addCleanup(temporary.cleanup)
        fixture=Fixture(Path(temporary.name),linux=linux,framework=not linux)
        self.addCleanup(fixture.close)
        capture=fixture.driver.capture()
        base,records=base_inputs(fixture.target)
        q=Record(budget=fixture.budget,settled=True,profile='development',
                 inputs=Record(base=base,release=fixture.roots['resource']),
                 tool=fixture.roots['tool'],sdk=fixture.roots['sdk'],resource=fixture.roots['resource'],
                 namespace=fixture.roots['tool'].record(fixture.target,'loader'),
                 _verify=lambda:[root.verify(False) for root in fixture.roots.values()])
        if linux:
            q.entries={'loader':'bin/ld'};q.captures=[capture]
            startup=Record(root=q.sdk,path='usr/lib/crt1.o',kind='elf',elf=Record(kind='REL'))
            library=Record(root=q.sdk,path='usr/lib/libc.a',kind='archive',elf=None)
            loader=Record(root=q.tool,path='bin/ld',kind='elf',elf=Record(kind='DYN',interpreter=None))
            generated=Record(root=q.resource,path='private-program',kind='elf',elf=Record(kind='DYN',interpreter=None))
            q.closures=[Record(files=[startup,library,loader,generated])]*5
        else:
            q.stubs=Record(files=[Record(dependencies=Record(
                provided=(('arm64-macos','/usr/lib/libSystem.B.dylib'),
                          ('arm64e-macos','/usr/lib/libSystem.B.dylib')),
                reexported=(('arm64-macos','/System/Library/Frameworks/AppKit.framework/AppKit'),)))])
            q.prerequisite_names=(('/usr/lib/libSystem.B.dylib',),('/missing/weak.dylib',))
            q.closure=Record(stages=[Record(captured=capture)])
        loaded=Record(base=base,budget=fixture.budget,all_records=lambda:records,
                      verify=q._verify,base_root=q.resource)
        facts={'architecture':'aarch64','os':{'name':'linux' if linux else 'macos','version':'fixture','build':'fixture'},
               'abi':{'family':'gnu' if linux else 'darwin','version':'fixture'},'image':None}
        return q,loaded,facts

    def test_mac_roles_keep_logical_names_and_borrow_complete_sdk_closure(self):
        q,_,_=self.fixture()
        roles=role_records(q)
        captured,data,prerequisites=roles.captured,roles.data,roles.prerequisites
        self.assertIs(captured,q.closure.stages[0].captured)
        rows={value['key']:value for value in prerequisites}
        self.assertEqual(rows['sdk-libraries']['names'],['/usr/lib/libSystem.B.dylib'])
        self.assertEqual(rows['sdk-frameworks']['names'],['/System/Library/Frameworks/AppKit.framework/AppKit'])
        self.assertEqual(rows['loader-absence']['names'],['/missing/weak.dylib'])
        for name in ('sdk-libraries','sdk-frameworks'):
            self.assertIs(data[name].record['files'],data['sysroot'].record['files'])
            self.assertIs(data[name].record['aliases'],data['sysroot'].record['aliases'])
            self.assertEqual(data[name].record['searches'],[])
        self.assertIs(data['loader'].record,q.namespace)

    def test_linux_roles_preserve_root_identity_and_deduplicate_stages(self):
        q,_,_=self.fixture(linux=True)
        roles=role_records(q);data,prerequisites=roles.data,roles.prerequisites
        rows={value['key']:value for value in prerequisites}
        self.assertEqual(rows['startup']['names'],[q.sdk.canonical+'/usr/lib/crt1.o'])
        self.assertEqual(rows['system-libraries']['names'],[q.sdk.canonical+'/usr/lib/libc.a'])
        self.assertEqual(rows['loader']['names'],[q.tool.canonical+'/bin/ld'])
        self.assertEqual(data['startup'].record['searches'],[])
        self.assertFalse(any('private-program' in name for row in prerequisites for name in row['names']))

    def test_composed_row_keeps_all_original_objects_and_exact_physical_bindings(self):
        for linux in (False,True):
            q,loaded,facts=self.fixture(linux)
            def observed(row,*_):return outcomes(row)
            with patch('configuration_host.qualification_compose.outcomes',side_effect=observed):
                result=compose(q,loaded,facts,{}, {})
            self.assertIs(result.row,result.assembly.pending[(q.inputs.base['target'],'development')])
            self.assertFalse(result.assembly.rows)
            self.assertIs(result.roles.captured,(q.captures[0] if linux else q.closure.stages[0].captured))
            self.assertIs(result.roles.data['loader'].record,q.namespace)
            self.assertEqual(dict((value['inventory'],value['root']) for value in result.inventories),result.binding_index)
            self.assertTrue(all(type(group) is list for group in result.roles.grouped_names))
            physical={key for key,value in result.assembly.objects.values.items() if value.kind in PHYSICAL}
            self.assertEqual({value['inventory'] for value in result.inventories},physical)
            for key,(_,raw,_) in loaded.all_records().items():
                self.assertEqual(result.assembly.objects.values[key].data,raw)
            expected={q.tool.canonical,q.sdk.canonical,q.resource.canonical}
            self.assertEqual({value['root'] for value in result.inventories},expected)

    def test_unsettled_and_foreign_loaded_owner_refuse(self):
        q,loaded,facts=self.fixture();q.settled=False
        with self.assertRaisesRegex(CaptureError,'settled'):role_records(q)
        q.settled=True;loaded.base=dict(loaded.base)
        with self.assertRaisesRegex(CaptureError,'exact loaded'):compose(q,loaded,facts,{}, {})

    def test_grouping_admission_precedes_role_table_construction(self):
        q,_,_=self.fixture()
        q.budget.limits.metadata=q.budget.retained+1
        with patch.object(q.sdk,'record') as record:
            with self.assertRaisesRegex(CaptureError,'metadata limit'):role_records(q)
            record.assert_not_called()


if __name__=='__main__':unittest.main()
