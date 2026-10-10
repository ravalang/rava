"""Local bindings and create-only publication preserve the admitted catalog."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from configuration_host.bounds import CaptureError
from configuration_host.catalog_publication import PHYSICAL, publish, _bindings, absolute
import test_configuration_catalog_assembly as fixtures


class PublicationTests(unittest.TestCase):
    def setUp(self):
        self.fixture = fixtures.CatalogAssemblyTests(); self.fixture.setUp()
        self.addCleanup(self.fixture.doCleanups)
        self.assembly = self.fixture.assembly
        row = self.fixture.capture()
        self.assembly.qualify(row,fixtures.outcomes(row),'maintainer','reviewer')
        self.folder = Path(self.fixture.temporary.name)
        self.destination = self.folder/'published'
        self.inventories = [{'inventory':key,'root':str(self.folder)}
                            for key,value in sorted(self.assembly.objects.values.items()) if value.kind in PHYSICAL]
        self.reports = [str(self.folder/'qualification.json')]

    def publish(self):
        publish(self.assembly,self.destination,self.inventories,self.reports)

    def test_complete_object_preimages_and_local_bindings_are_published(self):
        self.publish()
        catalog = (self.destination/'catalog.json').read_bytes()
        local = json.loads((self.destination/'local-bindings.json').read_bytes())
        self.assertEqual(local['catalog'],hashlib.sha256(catalog).hexdigest())
        self.assertEqual(local['inventories'],self.inventories)
        self.assertEqual(local['reports'],self.reports)
        self.assertEqual(len(local['objects']),len(self.assembly.objects.values))
        for row in local['objects']:
            self.assertEqual(Path(row['file']).read_bytes(),self.assembly.objects.values[row['digest']].data)

    def test_existing_directory_and_symlink_are_preserved(self):
        for symlink in (False,True):
            with self.subTest(symlink=symlink):
                self.destination = self.folder/('link' if symlink else 'existing')
                if symlink: self.destination.symlink_to(self.folder,target_is_directory=True)
                else: self.destination.mkdir()
                with self.assertRaises(FileExistsError): self.publish()
                self.assertEqual(self.destination.is_symlink(),symlink)

    def test_complete_unique_physical_binding_coverage_is_required(self):
        original = self.inventories
        for values in (original[:-1],[*original,original[-1]],
                       [{**original[0],'inventory':'0'*64},*original[1:]]):
            self.inventories = values
            with self.assertRaises(CaptureError): self.publish()
            self.assertFalse(self.destination.exists())

    def test_local_paths_and_reports_have_explicit_bounds(self):
        for invalid in ('relative','/a/../b','/a//b','/a\0b','/'+'x'*4096):
            with self.subTest(path=invalid),self.assertRaises(CaptureError): absolute(invalid)
        self.assertEqual(absolute('/'),'/')
        self.assertEqual(absolute('/café'),'/café')
        for reports in ([],self.reports*2,[self.reports[0]]*65):
            with self.assertRaises(CaptureError): _bindings(self.assembly.objects.values,self.inventories,reports)

    def test_partial_output_is_retained_on_write_failure(self):
        from configuration_host import catalog_publication as module
        original = module._write; calls = 0
        def failure(directory,name,data):
            nonlocal calls
            calls += 1
            if calls == 2: raise OSError('injected write failure')
            return original(directory,name,data)
        with patch.object(module,'_write',side_effect=failure),self.assertRaises(OSError): self.publish()
        self.assertEqual(len(list((self.destination/'objects').iterdir())),1)
        self.assertFalse((self.destination/'catalog.json').exists())

    def test_changed_output_file_rejects_settlement(self):
        from configuration_host import catalog_publication as module
        original = module._write
        def mutation(directory,name,data):
            result = original(directory,name,data)
            if name == 'local-bindings.json':
                (self.destination/'catalog.json').write_bytes(b'changed')
            return result
        with patch.object(module,'_write',side_effect=mutation),self.assertRaisesRegex(CaptureError,'changed'):
            self.publish()
        self.assertTrue(self.destination.exists())


    def test_replaced_output_directory_rejects_settlement(self):
        from configuration_host import catalog_publication as module
        original = module._write
        def mutation(directory,name,data):
            result = original(directory,name,data)
            if name == 'local-bindings.json':
                (self.destination/'objects').rename(self.destination/'old-objects')
                (self.destination/'objects').mkdir()
            return result
        with patch.object(module,'_write',side_effect=mutation),self.assertRaisesRegex(CaptureError,'pathname changed'):
            self.publish()
        self.assertTrue((self.destination/'old-objects').exists())

    def test_repeated_publication_releases_temporary_parent_and_index_owners(self):
        baseline = self.assembly.budget.retained
        self.publish()
        self.assertEqual(self.assembly.budget.retained,baseline)
        self.destination = self.folder/'published-again'
        self.publish()
        self.assertEqual(self.assembly.budget.retained,baseline)

    def test_publication_admission_precedes_destination_creation(self):
        self.assembly.budget.limits.metadata = self.assembly.budget.retained + 1
        with self.assertRaisesRegex(CaptureError,'metadata limit'): self.publish()
        self.assertFalse(self.destination.exists())

    def selection(self):
        store = self.folder.resolve()/'inputs'
        store.mkdir(mode=0o700, exist_ok=True)
        target, profile = next(iter(self.assembly.rows))
        return {'target':target, 'profile':profile, 'input_store':str(store)}

    def test_selection_names_the_published_catalog_and_exact_qualified_rows(self):
        selection = self.selection()
        before = self.assembly.budget.retained
        publish(self.assembly,self.destination,self.inventories,self.reports,selection=selection)
        raw = (self.destination/'host-selection.json').read_bytes()
        record = json.loads(raw)
        from configuration_catalog import _canonical
        self.assertEqual(raw,_canonical(record))
        self.assertLessEqual(len(raw),64*1024)
        self.assertEqual(record['schema'],'rava.host-selection')
        self.assertEqual(record['version'],1)
        self.assertEqual(record['catalog'],hashlib.sha256((self.destination/'catalog.json').read_bytes()).hexdigest())
        for key, name in (('catalog_file','catalog.json'),('bindings_file','local-bindings.json')):
            self.assertEqual(record[key],str(self.destination.resolve()/name))
        for key,value in selection.items(): self.assertEqual(record[key],value)
        self.assertEqual(record['approved'],[{'target':row['target'],'profile':row['profile'],
                                            'qualification':row['qualification']}
                                           for _,row in sorted(self.assembly.rows.items())])
        self.assertEqual(self.assembly.budget.retained,before)

    def test_selection_rejects_unqualified_rows_and_nonprivate_stores_before_publication(self):
        selection = self.selection()
        for invalid in ({**selection,'profile':'unqualified'}, {**selection,'extra':True},
                        {**selection,'input_store':'relative'}):
            with self.assertRaises(CaptureError):
                publish(self.assembly,self.destination,self.inventories,self.reports,selection=invalid)
            self.assertFalse(self.destination.exists())
        Path(selection['input_store']).chmod(0o755)
        with self.assertRaisesRegex(CaptureError,'private'):
            publish(self.assembly,self.destination,self.inventories,self.reports,selection=selection)
        self.assertFalse(self.destination.exists())

    def test_selection_store_symlinks_and_replacement_reject(self):
        selection = self.selection()
        store = Path(selection['input_store'])
        link = self.folder.resolve()/'linked-inputs'
        link.symlink_to(store,target_is_directory=True)
        with self.assertRaises(OSError):
            publish(self.assembly,self.destination,self.inventories,self.reports,
                    selection={**selection,'input_store':str(link)})
        self.assertFalse(self.destination.exists())
        from configuration_host import catalog_publication as module
        original = module._write
        def replace(directory,name,data):
            result = original(directory,name,data)
            if name == 'host-selection.json':
                store.rename(self.folder/'original-inputs')
                store.mkdir(mode=0o700)
            return result
        with patch.object(module,'_write',side_effect=replace),self.assertRaisesRegex(CaptureError,'pathname changed'):
            publish(self.assembly,self.destination,self.inventories,self.reports,selection=selection)

    def test_selection_peak_admission_is_released_after_failure(self):
        selection = self.selection()
        before = self.assembly.budget.retained
        self.assembly.budget.peak = before
        publish(self.assembly,self.destination,self.inventories,self.reports,selection=selection)
        peak = self.assembly.budget.peak
        self.assertEqual(self.assembly.budget.retained,before)
        self.destination = self.folder/'short-selection'
        self.assembly.budget.limits.metadata = peak-1
        with self.assertRaisesRegex(CaptureError,'metadata limit'):
            publish(self.assembly,self.destination,self.inventories,self.reports,selection=selection)
        self.assertEqual(self.assembly.budget.retained,before)
        self.assertFalse(self.destination.exists())


if __name__ == '__main__': unittest.main()
