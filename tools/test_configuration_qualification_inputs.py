"""Live setup keeps canonical preimages and explicit target identity pinned."""
from contextlib import ExitStack
import json
from pathlib import Path
import tempfile
import unittest

from configuration_catalog import _canonical
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.inventory import Root
from configuration_host.qualification_inputs import Loaded, document
from test_configuration_catalog_assembly import base_inputs


class QualificationInputTests(unittest.TestCase):
    def setUp(self):
        self.stack=ExitStack();self.addCleanup(self.stack.close)
        self.directory=Path(self.stack.enter_context(tempfile.TemporaryDirectory()))
        self.budget=Budget()
        self.base_path=self.directory/'base';self.base_path.mkdir()
        self.release_path=self.directory/'release';self.release_path.mkdir()
        self.base_root=self.stack.enter_context(Root(self.base_path,self.budget))
        self.release_root=self.stack.enter_context(Root(self.release_path,self.budget))
        self.target='aarch64-apple-darwin'
        self.base,self.records=base_inputs(self.target)
        (self.base_path/'objects').mkdir()
        for identity,(_,raw,_) in self.records.items():
            (self.base_path/'objects'/identity).write_bytes(raw)
        self.standard={'toolchain_version':self.base['release_version'],
                       'language_profile':self.base['language_profile'],
                       'bundle_digest':self.base['expected_standard_bundle_digest'],
                       'bridge_digest':self.base['private_bridge'],'payload':[{'sentinel':'whole object retained'}]}
        self.release={'target':self.target,'version':self.base['release_version'],'standard_library':self.standard}
        self.write()

    def write(self):
        (self.base_path/'base-release.json').write_bytes(_canonical(self.base))
        (self.release_path/'release.json').write_text(json.dumps(self.release,indent=2)+'\n')

    def load(self):return Loaded(self.target,self.base_root,self.release_root)

    def test_artifacts_load_first_and_all_semantic_preimages_enter_at_composition(self):
        loaded=self.load()
        self.assertEqual(set(loaded.records),set(self.base['artifacts'].values()))
        self.assertEqual(loaded.standard_identity,self.standard)
        self.assertIs(loaded.standard_identity,loaded.release_document.value['standard_library'])
        before=self.budget.retained
        self.assertEqual(loaded.all_records(),self.records)
        self.assertGreater(self.budget.retained,before)
        retained=self.budget.retained
        self.assertIs(loaded.all_records(),loaded.records)
        self.assertEqual(self.budget.retained,retained)
        self.assertEqual(loaded.base_document.data,_canonical(self.base))

    def test_explicit_target_role_and_object_set_refuse_substitution(self):
        with self.assertRaisesRegex(CaptureError,'target differs'):
            Loaded('aarch64-unknown-linux-gnu',self.base_root,self.release_root)
        self.doCleanups();self.setUp()
        self.base['artifacts']['runtime']=self.base['artifacts']['compiler'];self.write()
        with self.assertRaisesRegex(CaptureError,'distinct identities'):self.load()
        self.doCleanups();self.setUp()
        self.base['objects'][0]['kind']='substitution';self.write()
        with self.assertRaisesRegex(CaptureError,'kind or length'):self.load()

    def test_original_object_digest_and_length_are_required(self):
        identity=self.base['artifacts']['runtime']
        target=self.base_path/'objects'/identity
        value=json.loads(target.read_bytes());value['files'][0]['length']+=1
        target.write_bytes(_canonical(value))
        with self.assertRaisesRegex(CaptureError,'original digest'):self.load()

    def test_changed_captured_inputs_and_deferred_preimage_reject(self):
        loaded=self.load()
        (self.release_path/'release.json').write_bytes(b'{}')
        with self.assertRaisesRegex(CaptureError,'changed'):loaded.verify()
        self.doCleanups();self.setUp();loaded=self.load()
        (self.base_path/'objects'/self.base['compiler']).write_bytes(b'{}\n')
        with self.assertRaisesRegex(CaptureError,'original digest'):loaded.all_records()

    def test_noncanonical_duplicate_and_unsupported_json_reject(self):
        for raw in (b'{"a":1}\n ',b'{"a":1,"a":2}\n',b'{"a":NaN}\n',b'[]\n',b'{"a":0.5}\n'):
            with self.subTest(raw=raw):
                name='input-'+str(len(self.base_root.files))+'.json'
                (self.base_path/name).write_bytes(raw)
                with self.assertRaisesRegex(CaptureError,'malformed|canonical'):
                    document(self.base_root,name)
        self.assertEqual(document(self.base_root,'base-release.json').value,self.base)

    def test_record_read_and_parse_have_exact_metadata_boundary(self):
        raw=b'{"label":"retained source"}\n';(self.base_path/'record.json').write_bytes(raw)
        document(self.base_root,'record.json');peak=self.budget.peak
        # Repeat the identical Root and one-record sequence from an empty ledger.
        def observed(maximum=None):
            budget=Budget(Limits(metadata=maximum)) if maximum else Budget()
            with Root(self.base_path,budget) as root:
                value=document(root,'record.json')
                self.assertEqual(value.data,raw)
                return budget.peak
        peak=observed();self.assertEqual(observed(peak),peak)
        with self.assertRaises(CaptureError):observed(peak-1)

    def test_header_standard_and_release_identity_are_bound(self):
        self.release['standard_library']['bundle_digest']='a'*64;self.write()
        with self.assertRaisesRegex(CaptureError,'Standard header'):self.load()
        self.doCleanups();self.setUp()
        self.release['version']='different';self.write()
        with self.assertRaisesRegex(CaptureError,'release header'):self.load()


if __name__=='__main__':unittest.main()
