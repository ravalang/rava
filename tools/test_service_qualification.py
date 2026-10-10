"""Checks for qualification result completeness and exact source identity."""
import hashlib,json,tempfile,unittest
from pathlib import Path
from qualify_service_workflows import verify_source,gate_counts,workflow_counts
from qualify_m07 import complete_workflow_counts
from complete_programs import MEETING_CASES
class QualificationTests(unittest.TestCase):
    def test_complete_program_workflow_counts_come_from_evidence(self):
        report = json.loads((Path(__file__).parent / 'verification/complete_program_workflow_rows.json').read_text())
        rows = [row for row in report['results'] if 'case' in row]
        preparation = [row for row in report['results'] if 'case' not in row]
        self.assertTrue(preparation)
        self.assertEqual(complete_workflow_counts(report), workflow_counts(rows, len(MEETING_CASES)))
        for bad in [rows[:-1], rows + [rows[0]], [{**r, 'status': 'failed'} for r in rows],
                    [{**r, 'case': 'unknown-' + r['case']} for r in rows],
                    [{**r, 'program': 'other'} for r in rows],
                    [{k:v for k,v in r.items() if k != 'engine'} for r in rows],
                    [{k:v for k,v in r.items() if k != 'case'} for r in rows]]:
            with self.assertRaises(ValueError):
                complete_workflow_counts({'results': preparation + bad})
    def test_workflow_requires_every_case_in_both_engines(self):
        rows=[{'case':name,'engine':engine,'status':'passed'}for name in ['a','b']for engine in ['reference','native']]
        self.assertEqual(workflow_counts(rows,2)['executions'],4)
        for bad in [rows[:-1],rows+[rows[0]],[{**r,'status':'failed'}for r in rows]]:
            with self.assertRaises(ValueError):workflow_counts(bad,2)
    def test_source_checks_actual_bytes(self):
        with tempfile.TemporaryDirectory()as root:
            root=Path(root);(root/'source').write_bytes(b'exact');m={'files':{'source':hashlib.sha256(b'exact').hexdigest()}}
            self.assertEqual(verify_source(root,m),1);(root/'source').write_bytes(b'changed')
            with self.assertRaises(ValueError):verify_source(root,m)
    def test_gate_counts_require_finished_smoke_stages(self):
        log="test result: ok. 10 passed\nDoc-tests sample\nrunning 1 test\ntest result: ok. 1 passed\nRan 7 tests\n'passed': 191, 'failed': 0, 'skipped': 0\n'passed': 37, 'failed': 0, 'skipped': 0\n\"passed\": 54\nRust, Python, specification, and native source verification completed."
        self.assertEqual(gate_counts(log)['rust'],10);self.assertEqual(gate_counts(log)['documentation'],1)
        for bad in [log.replace('191','190'),log.replace('completed.','pending.'),log+'\ntest result: FAILED']:
            with self.assertRaises(ValueError):gate_counts(bad)
    def test_non_native_engine_is_rejected(self):
        with self.assertRaises(ValueError):workflow_counts([{'case':'a','engine':'mock','status':'passed'}],1)
if __name__=='__main__':unittest.main()
