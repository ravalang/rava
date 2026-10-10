import json,unittest,sys
from pathlib import Path
from cases import cases
from trace_oracle import ExpectedBatch,verify_trace
ROOT=next(p for p in Path(__file__).resolve().parents if (p/'docs/spec/v0.1/tools/check_spec.py').exists())
sys.path.insert(0,str(ROOT/'docs/spec/v0.1/tools'));import check_spec
class SourceTests(unittest.TestCase):
    def test_unique_fixed_cases(self):
        rows=cases();self.assertEqual(len(rows),45);self.assertEqual(len({r.name for r in rows}),len(rows))
        self.assertTrue(all((r.output is None)!=(r.diagnostic is None) for r in rows))
    def test_all_sources_parse(self):
        parser=check_spec.create_parser()
        for row in cases():
            with self.subTest(name=row.name):check_spec.parse_source(parser,row.source)
    def test_fixture_record_matches_generator(self):
        from dataclasses import asdict
        self.assertEqual(json.loads(Path(__file__).with_name('source-cases.json').read_text()),[asdict(row) for row in cases()])
class TraceTests(unittest.TestCase):
    def event(self,kind,index=None,outcome=None):return {k:v for k,v in dict(kind=kind,index=index,outcome=outcome).items() if v is not None}
    def test_out_of_order_completion_preserves_input_order(self):
        e=self.event;trace=[e('admitted',0),e('admitted',1),e('settled',1,'imperfect'),e('admitted',2),e('settled',2,'perfect'),e('settled',0,'perfect')]
        self.assertEqual(verify_trace(ExpectedBatch(3,2),trace,{0:'perfect',1:'imperfect',2:'perfect'},[],[])['maximum_live'],2)
    def test_failfast_drains_already_admitted(self):
        e=self.event;trace=[e('admitted',0),e('admitted',1),e('settled',1,'imperfect'),e('settled',0,'perfect')]
        self.assertEqual(verify_trace(ExpectedBatch(4,2,True),trace,{0:'perfect',1:'imperfect'},[2,3],[])['unstarted'],2)
    def test_failfast_cannot_admit_after_observation(self):
        e=self.event;trace=[e('admitted',0),e('settled',0,'imperfect'),e('admitted',1)]
        with self.assertRaises(ValueError):verify_trace(ExpectedBatch(2,1,True),trace,{0:'imperfect'},[],[1])
    def test_cancel_preserves_external_uncertainty(self):
        e=self.event;trace=[e('admitted',0),e('admitted',1),e('cancel-requested'),e('settled',0,'perfect'),e('externally-uncertain',1)]
        self.assertEqual(verify_trace(ExpectedBatch(3,2),trace,{0:'perfect'},[2],[1])['uncertain'],1)
    def test_missing_running_job_fails(self):
        with self.assertRaises(ValueError):verify_trace(ExpectedBatch(1,1),[self.event('admitted',0)],{},[],[])
    def test_zero_admission_starts_none(self):
        self.assertEqual(verify_trace(ExpectedBatch(3,0),[],{},[0,1,2],[])['admitted'],0)
    def test_empty_batch_is_fully_accounted(self):self.assertEqual(verify_trace(ExpectedBatch(0,1),[],{},[],[])['maximum_live'],0)
    def test_bound_cannot_be_exceeded(self):
        with self.assertRaises(ValueError):verify_trace(ExpectedBatch(2,1),[self.event('admitted',0),self.event('admitted',1)],{},[],[0,1])
    def test_duplicate_final_index_fails(self):
        with self.assertRaises(ValueError):verify_trace(ExpectedBatch(2,1),[],{},[0,0,1],[])
    def test_outcomes_cannot_be_dropped(self):
        e=self.event
        with self.assertRaises(ValueError):verify_trace(ExpectedBatch(1,1),[e('admitted',0),e('settled',0,'imperfect')],{0:'perfect'},[],[])
if __name__=='__main__':unittest.main()

class RunnerTests(unittest.TestCase):
    def test_negative_requires_error_exit_and_exact_code(self):
        from run_source import expected_diagnostic
        from native_qualification import ProcessResult
        text=json.dumps({'diagnostics':[{'code':'E_TASK_TRANSFER'}]})
        self.assertTrue(expected_diagnostic(ProcessResult([],1,'',text,0),'E_TASK_TRANSFER')[0])
        self.assertFalse(expected_diagnostic(ProcessResult([],0,'',text,0),'E_TASK_TRANSFER')[0])
        self.assertFalse(expected_diagnostic(ProcessResult([],1,'',text,0),'E_TYPE')[0])
    def test_timeout_and_invalid_json_cannot_pass(self):
        from run_source import expected_diagnostic
        from native_qualification import ProcessResult
        self.assertFalse(expected_diagnostic(ProcessResult([],1,'','{"diagnostics":[{"code":"E_TYPE"}]}',0,timed_out=True),'E_TYPE')[0])
        self.assertFalse(expected_diagnostic(ProcessResult([],1,'','crashed',0),'E_TYPE')[0])
    def test_manifest_follows_task_grant_contract(self):
        from run_source import manifest
        row={'maximum':3,'state':True};text=manifest(row)
        self.assertIn('kind="task"\nmaximum_tasks=3',text);self.assertIn('maximum_cells=64',text)
        self.assertNotIn('maximum_cells',manifest({'maximum':1,'state':False}))
