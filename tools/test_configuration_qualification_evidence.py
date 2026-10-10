"""Catalog checks bind completed native stages and retained byte observations."""
from dataclasses import replace
from types import SimpleNamespace
import unittest

from configuration_host.bounds import CaptureError
from configuration_host.catalog_assembly import CHECKS
from configuration_host.catalog_objects import encode
from configuration_host.qualification_evidence import outcomes
import test_configuration_qualification_macos as native


class EvidenceTests(unittest.TestCase):
    def setUp(self):
        self.fixture=native.MacQualificationTests('test_five_stages_join_actual_objects_runtime_and_expected_outputs')
        self.fixture.setUp();self.addCleanup(self.fixture.doCleanups)
        self.qualification=self.fixture.runner.run()
        self.qualification.closure.cache=SimpleNamespace(identity='cache-uuid',members=(1,2))
        self.qualification.closure.graph=SimpleNamespace(files=(1,2,3),edge_count=4,contexts=(1,),depth=lambda:2)
        self.row=SimpleNamespace(target='aarch64-apple-darwin',profile='development',toolchain_digest='a'*64,
                                 compiler_artifact=self.qualification.inputs.base['artifacts']['compiler'])
        self.regressions={'status':'passed','checks':['entry-substitution','candidate-appearance'],
                          'source':'0'*40,'command':['fixture-only-regressions']}
        self.provenance={'source':'1'*40,'build_command':['cargo','build','--example','catalog_qualification'],
                         'helper_sha256':self.qualification.inputs.helper.files['emitter']['digest']}

    def report(self):return outcomes(self.row,self.qualification,self.regressions,self.provenance)

    def test_seven_records_bind_exact_commands_bytes_source_and_pair(self):
        value=self.report()
        self.assertEqual(set(value),CHECKS)
        for key,record in value.items():
            self.assertEqual(record['key'],key)
            self.assertEqual(record['toolchain_digest'],self.row.toolchain_digest)
            self.assertEqual(record['compiler_artifact'],self.row.compiler_artifact)
            self.assertEqual(record['status'],'passed')
            encoded=encode(record,self.qualification.budget,16*1024*1024)
            charge=encoded.charge;del encoded;self.qualification.budget.release(charge)
        cases=value['native']['details']['cases']
        self.assertEqual(len(cases),5)
        self.assertIn('9007199254740993',cases[0]['source']['text'])
        self.assertEqual(cases[0]['helper_receipt']['source']['sha256'],cases[0]['source']['digest'])
        self.assertEqual(cases[1]['reference']['stdout'],cases[1]['native']['stdout'])
        self.assertIn('δ',value['relocation']['details']['relocated']['directory'])
        self.assertEqual(value['standard']['details']['manifest'],self.qualification.inputs.standard_manifest)
        self.assertEqual(value['tool-closure']['details']['images'],3)

    def test_unsettled_or_other_row_rejects(self):
        self.qualification.settled=False
        with self.assertRaisesRegex(CaptureError,'settled'):self.report()
        self.qualification.settled=True;self.row.profile='release'
        with self.assertRaisesRegex(CaptureError,'row differs'):self.report()

    def test_regression_and_helper_build_receipts_are_required(self):
        self.regressions['checks']=['entry-substitution']
        with self.assertRaisesRegex(CaptureError,'substitution and appearance'):self.report()
        self.regressions['checks'].append('candidate-appearance')
        self.provenance['helper_sha256']='e'*64
        with self.assertRaisesRegex(CaptureError,'captured executable'):self.report()

    def test_runtime_and_native_outcomes_are_rechecked(self):
        original=self.qualification.results[0]
        self.qualification.results[0]=replace(original,link_inputs=SimpleNamespace(runtime_observed=False,rows=()))
        with self.assertRaisesRegex(CaptureError,'observed paired runtime'):self.report()
        self.qualification.results[0]=replace(original,native=replace(original.native,stdout=b'wrong'))
        with self.assertRaisesRegex(CaptureError,'native output'):self.report()


if __name__=='__main__':unittest.main()
