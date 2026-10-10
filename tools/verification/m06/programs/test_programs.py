import copy,json,unittest
from pathlib import Path
from run_programs import exact_process,validate_cases,normal_path,manifest
from native_qualification import ProcessResult
class ProgramTests(unittest.TestCase):
    def rows(self):return json.loads(Path(__file__).with_name('cases.json').read_text())
    def test_twelve_unique_cases(self):self.assertEqual(len(validate_cases(self.rows())),12)
    def test_duplicate_cases_rejected(self):
        rows=self.rows();rows.append(rows[0])
        with self.assertRaises(ValueError):validate_cases(rows)
    def test_empty_case_selection_rejected(self):
        with self.assertRaises(ValueError):validate_cases([])
    def test_no_output_oracle_rejected(self):
        rows=self.rows();rows[0]['expected_stdout']=''
        with self.assertRaises(ValueError):validate_cases(rows)
    def test_nested_single_permit(self):
        row=next(r for r in self.rows()if r['name']=='nested_documents_one_permit');self.assertEqual(row['maximum'],1)
    def test_stopped_job_has_no_file(self):
        row=next(r for r in self.rows()if r['name'].startswith('stopped_batch'));self.assertEqual(row['outputs'],{})
    def test_save_collision_keeps_original(self):
        row=next(r for r in self.rows()if r['name']=='save_collision_preserves_document');self.assertEqual(row['existing_outputs'],row['outputs'])
    def test_audio_controls_same_bytes(self):
        rows=[r for r in self.rows()if r['name'].startswith('audio_')];self.assertEqual(rows[0]['inputs'],rows[1]['inputs'])
    def test_exact_numeric_fixture(self):
        row=next(r for r in self.rows()if r['name']=='exact_json_file_in_worker');self.assertIn(b'9007199254740993',bytes.fromhex(row['outputs']['canonical.json']))
    def test_success_process(self):self.assertTrue(exact_process(ProcessResult([],0,'true\n','',0),'true\n'))
    def test_crash_rejected(self):self.assertFalse(exact_process(ProcessResult([],-6,'true\n','',0),'true\n'))
    def test_timeout_rejected(self):self.assertFalse(exact_process(ProcessResult([],0,'true\n','',0,timed_out=True),'true\n'))
    def test_extra_output_rejected(self):self.assertFalse(exact_process(ProcessResult([],0,'true\nmore\n','',0),'true\n'))
    def test_stderr_rejected(self):self.assertFalse(exact_process(ProcessResult([],0,'true\n','warning',0),'true\n'))
    def test_paths_confined(self):
        for name in ['../file','/tmp/file','a/b','']:
            with self.assertRaises(ValueError):normal_path(name)
    def test_required_grants_explicit(self):
        value=manifest(self.rows()[0])
        for name in ['[grants.reader]','[grants.writer]','[grants.workers]','persistence="durable"']:self.assertIn(name,value)
if __name__=='__main__':unittest.main()
