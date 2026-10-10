"""Settled host packs retain exact evidence before coordinator review."""
import hashlib
import json
from pathlib import Path
import unittest
from unittest.mock import patch

from configuration_host.bounds import CaptureError
from configuration_host.catalog_publication import PHYSICAL
from configuration_host.probe import Probes, Result
from configuration_host.qualification_pack import publish
import test_configuration_catalog_assembly as fixtures


class PendingPackTests(unittest.TestCase):
    def setUp(self):
        self.fixture=fixtures.CatalogAssemblyTests();self.fixture.setUp()
        self.addCleanup(self.fixture.doCleanups)
        self.assembly=self.fixture.assembly
        self.row=self.fixture.capture()
        self.checks=fixtures.outcomes(self.row)
        self.folder=Path(self.fixture.temporary.name)
        self.destination=self.folder/'pending'
        self.provenance={'source':'1'*40,'build_command':['cargo','build'], 'helper_sha256':'2'*64}
        self.checks['compiler-identity']['details']['provenance']=self.provenance
        self.inventories=[{'inventory':key,'root':str(self.folder)} for key,value in
                          sorted(self.assembly.objects.values.items()) if value.kind in PHYSICAL]
        self.probes=Probes(self.assembly.budget)
        self.probes.results=[Result(('/selected/clang','-###'),(('HOME','/private/home'),),
                                   '/',0,None,12,b'original stdout\n',b'original stderr\n')]
        self.verifications=0

    def verify(self):
        self.verifications+=1

    def publish(self):
        return publish(self.assembly,self.row,self.checks,self.inventories,self.provenance,
                       self.probes,self.destination,self.verify)

    def test_exact_preimages_checks_probes_and_pending_identity(self):
        receipt=self.publish()
        raw=(self.destination/'pending.json').read_bytes();index=json.loads(raw)
        self.assertEqual(receipt,{'digest':hashlib.sha256(raw).hexdigest(),'length':len(raw),'status':'pending-review'})
        self.assertEqual(self.verifications,2)
        self.assertEqual(index['status'],'pending-review')
        self.assertEqual(index['provenance'],self.provenance)
        self.assertEqual(index['base'],self.assembly.bases[self.row.target])
        self.assertEqual(index['inventories'],self.inventories)
        self.assertEqual(index['row']['toolchain'],self.row.toolchain)
        self.assertFalse((self.destination/'catalog.json').exists())
        self.assertFalse(self.assembly.rows)
        for value in index['objects']:
            original=self.assembly.objects.values[value['digest']]
            self.assertEqual((self.destination/'objects'/value['digest']).read_bytes(),original.data)
            self.assertEqual(value['kind'],original.kind)
            self.assertEqual(value['references'],[{'kind':kind,'digest':key} for kind,key in original.references])
            self.assertNotIn(value['kind'],('qualification','evidence'))
        self.assertEqual({value['key'] for value in index['checks']},fixtures.CHECKS)
        for check in index['checks']:
            data=(self.destination/check['file']).read_bytes()
            self.assertEqual(check['digest'],hashlib.sha256(data).hexdigest())
            self.assertEqual(check['length'],len(data))
            self.assertEqual(json.loads(data),self.checks[check['key']])
        self.assertEqual(index['probes'][0]['arguments'],list(self.probes.results[0].arguments))
        self.assertEqual(index['probes'][0]['environment'],dict(self.probes.results[0].environment))
        for stream in ('stdout','stderr'):
            value=index['probes'][0][stream];raw=getattr(self.probes.results[0],stream)
            self.assertEqual((self.destination/value['file']).read_bytes(),raw)
            self.assertEqual(value['digest'],hashlib.sha256(raw).hexdigest())
            self.assertEqual(value['length'],len(raw))

    def test_existing_output_is_preserved(self):
        self.destination.symlink_to(self.folder,target_is_directory=True)
        with self.assertRaises(FileExistsError):self.publish()
        self.assertTrue(self.destination.is_symlink())

    def test_qualified_or_second_pending_row_is_refused(self):
        self.fixture.capture('release')
        with self.assertRaisesRegex(CaptureError,'one unqualified'):self.publish()
        self.assertFalse(self.destination.exists())
        self.assembly.pending.pop((self.row.target,'release'))
        self.assembly.qualify(self.row,self.checks,'maintainer','reviewer')
        with self.assertRaisesRegex(CaptureError,'one unqualified'):self.publish()

    def test_changed_check_or_provenance_is_refused(self):
        for change in ('missing','row','status','provenance'):
            saved=self.checks
            self.checks={key:{**value,'details':dict(value['details'])} for key,value in saved.items()}
            if change=='missing':self.checks.pop('native')
            elif change=='row':self.checks['native']['toolchain_digest']='0'*64
            elif change=='status':self.checks['native']['status']='failed'
            else:self.checks['compiler-identity']['details']['provenance']={**self.provenance,'source':'3'*40}
            with self.subTest(change=change),self.assertRaises(CaptureError):self.publish()
            self.assertFalse(self.destination.exists());self.checks=saved

    def test_physical_coverage_and_duplicate_rows_are_refused(self):
        saved=self.inventories
        for values in (saved[:-1],saved+saved[-1:], [{**saved[0],'inventory':'0'*64},*saved[1:]]):
            self.inventories=values
            with self.assertRaises(CaptureError):self.publish()
            self.assertFalse(self.destination.exists())

    def test_changed_output_and_directory_fail_settlement(self):
        from configuration_host import qualification_pack as module
        original=module._write
        for kind in ('file','directory'):
            self.destination=self.folder/kind
            def mutation(directory,name,data):
                result=original(directory,name,data)
                if name=='pending.json':
                    if kind=='file':(self.destination/'checks/native.json').write_bytes(b'changed')
                    else:
                        (self.destination/'probes').rename(self.destination/'old-probes')
                        (self.destination/'probes').mkdir()
                return result
            with patch.object(module,'_write',side_effect=mutation),self.assertRaises(CaptureError):self.publish()
            self.assertTrue(self.destination.exists())

    def test_write_or_final_input_failure_keeps_partial_evidence(self):
        from configuration_host import qualification_pack as module
        original=module._write
        def failure(directory,name,data):
            if name=='native.json':raise OSError('injected write failure')
            return original(directory,name,data)
        with patch.object(module,'_write',side_effect=failure),self.assertRaises(OSError):self.publish()
        self.assertTrue((self.destination/'objects').is_dir())
        self.assertFalse((self.destination/'pending.json').exists())
        self.destination=self.folder/'final-failure';self.verifications=0
        def final_failure():
            self.verifications+=1
            if self.verifications==2:raise CaptureError('changed final input')
        self.verify=final_failure
        with self.assertRaisesRegex(CaptureError,'changed final input'):self.publish()
        self.assertTrue((self.destination/'pending.json').exists())

    def test_publication_releases_temporary_owners(self):
        baseline=self.assembly.budget.retained
        self.publish()
        self.assertEqual(self.assembly.budget.retained,baseline+1024)
        self.destination=self.folder/'second'
        self.publish()
        self.assertEqual(self.assembly.budget.retained,baseline+2048)

    def test_aggregate_checks_and_metadata_have_prepublication_bounds(self):
        from configuration_host.catalog_objects import measure
        total=sum(measure(value,16*1024*1024)[0] for value in self.checks.values())
        self.assembly.budget.limits.evidence=total-1
        with self.assertRaisesRegex(CaptureError,'evidence total'):self.publish()
        self.assertFalse(self.destination.exists())
        self.assembly.budget.limits.evidence=16*1024*1024
        self.assembly.budget.limits.metadata=self.assembly.budget.retained+1
        with self.assertRaisesRegex(CaptureError,'metadata limit'):self.publish()
        self.assertFalse(self.destination.exists())


if __name__=='__main__':unittest.main()
