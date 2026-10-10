"""Contracts for the integrated qualification runner and explicit milestone activation."""
from dataclasses import replace
import unittest
from m05_acceptance import activate_milestone, corpus

class MilestoneActivationTests(unittest.TestCase):
    def test_default_preserves_historical_sources_and_expectations(self):
        source,_=corpus(0)
        actual,activated=activate_milestone(source,'M05')
        self.assertEqual(actual,source);self.assertEqual(activated,[])
    def test_m06_activates_only_declared_semantic_expectations(self):
        source,_=corpus(0);actual,activated=activate_milestone(source,'M06')
        expected=[c.name for c in source if c.later_milestone=='M06']
        self.assertEqual(activated,expected);self.assertEqual(len(expected),5)
        for before,after in zip(source,actual):
            self.assertEqual(before.source,after.source)
            if before.name in activated:
                self.assertEqual(after.diagnostic,'E_TYPE');self.assertEqual(after.verification_layer,'semantic')
                self.assertEqual(before.diagnostic,'E_UNAVAILABLE')
            else:self.assertEqual(before,after)
    def test_incomplete_activation_is_rejected(self):
        source,_=corpus(0);case=next(c for c in source if c.later_milestone=='M06')
        with self.assertRaises(ValueError):activate_milestone([replace(case,later_diagnostic=None)],'M06')
    def test_unknown_milestone_is_rejected(self):
        with self.assertRaises(ValueError):activate_milestone([],'M07')


from copy import deepcopy
from pathlib import Path
import json,os,sys,tempfile
from m06_campaign import validate_plan,validate_report,resume_stage,execute_process
from qualify_service_workflows import sha

class CampaignTests(unittest.TestCase):
    def stage(self):return {'name':'example','script':'script.py','arguments':[],'schema':'counts','expected_passed':2,'timeout_seconds':30}
    def report(self):return {'status':'passed','counts':{'passed':2,'failed':0,'skipped':0},'results':[{'name':'one','status':'passed'},{'name':'two','status':'passed'}]}
    def test_fixed_plan_contains_all_28_stages(self):
        root=Path(__file__).resolve().parent.parent;plan=json.loads((root/'tools/verification/m06/campaign.json').read_text())
        stages=validate_plan(plan,root);self.assertEqual(len(stages),28);self.assertEqual(sum(s['expected_passed']for s in stages),8088)
    def test_invalid_plan_shapes(self):
        with tempfile.TemporaryDirectory()as d:
            root=Path(d);(root/'script.py').write_text('pass\n');base={'version':1,'milestone':'M06-05','stages':[self.stage()]}
            validate_plan(base,root)
            for patch in [{'stages':[]},{'version':2},{'stages':[self.stage(),self.stage()]},{'stages':[{}]},{'stages':[None]}]:
                with self.assertRaises(ValueError):validate_plan({**base,**patch},root)
            for field,value in [('script','../script.py'),('script','missing.py'),('expected_passed',0),('expected_passed',True),('schema','unknown'),('timeout_seconds',0),('arguments',[1])]:
                stage={**self.stage(),field:value}
                with self.subTest(field=field),self.assertRaises(ValueError):validate_plan({**base,'stages':[stage]},root)
    def test_complete_report(self):self.assertEqual(validate_report(self.report(),self.stage()),{'passed':2,'failed':0,'skipped':0})
    def test_reject_failed_missing_empty_and_inconsistent_reports(self):
        reports = [
            {}, {'status':'running'}, None, [],
            {**self.report(), 'success':False},
            {**self.report(), 'counts':{'passed':1}},
            {**self.report(), 'results':[{'status':'failed'}]},
            {**self.report(), 'results':[{'passed':False}]},
            {**self.report(), 'results':{}},
        ]
        for key,value in [('failed',1),('skipped',1),('pending',1),('failed',-1),('failed',False)]:
            reports.append({**self.report(), 'counts':{'passed':2,key:value}})
        for report in reports:
            with self.subTest(report=report), self.assertRaises(ValueError):
                validate_report(report,self.stage())
    def test_independent_record_completeness_regressions(self):
        path=Path(__file__).resolve().parent/'verification/m06/report-validation-cases.json'
        for row in json.loads(path.read_text()):
            with self.subTest(case=row['name']):
                if row['expected_accepted']:
                    validate_report(row['input'],row['stage'])
                else:
                    with self.assertRaises(ValueError):validate_report(row['input'],row['stage'])
    def test_source_origin_counts(self):
        stage={**self.stage(),'schema':'checks'}
        self.assertEqual(validate_report({'success':True,'checks':2,'passed':2,'results':[{'name':'one','passed':True},{'name':'two','passed':True}]},stage)['passed'],2)
        with self.assertRaises(ValueError):validate_report({'success':True,'checks':3,'passed':2},stage)
    def test_documented_count_requires_each_group(self):
        stage={**self.stage(),'schema':'programs'}
        report={'success':True,'total_programs':2,'results':[{'source':'x'}],'package_examples':[{'name':'p'}],'runtime_examples':[]}
        with self.assertRaises(ValueError):validate_report(report,stage)
    def test_resume_hash_and_command_binding(self):
        with tempfile.TemporaryDirectory()as d:
            root=Path(d);(root/'script.py').write_text('pass\n');(root/'report.json').write_text(json.dumps(self.report()));(root/'stage.log').write_text('passed\n')
            stage=self.stage();row={'name':'example','status':'passed','exit_code':0,'timed_out':False,'command':['script.py'],'script_sha256':sha(root/'script.py'),'report':'report.json','log':'stage.log','report_sha256':sha(root/'report.json'),'log_sha256':sha(root/'stage.log'),'counts':{'passed':2,'failed':0,'skipped':0}}
            self.assertEqual(resume_stage(row,stage,['script.py'],root,root),row)
            for patch in [{'command':['changed']},{'status':'running'},{'report_sha256':'0'*64},{'report':'../report.json'},{'exit_code':7},{'timed_out':True}]:
                with self.assertRaises(ValueError):resume_stage({**row,**patch},stage,['script.py'],root,root)
    def test_timeout_ends_owned_process(self):
        with tempfile.TemporaryDirectory()as d:
            root=Path(d);code,timed=execute_process([sys.executable,'-c','import time;time.sleep(60)'],root/'log',root,os.environ,0.05)
            self.assertTrue(timed);self.assertNotEqual(code,0)
    def test_nonzero_exit_preserved(self):
        with tempfile.TemporaryDirectory()as d:
            root=Path(d);code,timed=execute_process([sys.executable,'-c','raise SystemExit(7)'],root/'log',root,os.environ,5)
            self.assertEqual(code,7);self.assertFalse(timed)


class ProcessScopeTests(unittest.TestCase):
    def test_exited_group_race_preserves_real_permission_errors(self):
        from m06_campaign import _signal_owned_group
        from unittest.mock import Mock, patch
        process = Mock(pid=12345)
        with patch('m06_campaign.os.killpg', side_effect=PermissionError('group gone')):
            process.wait.return_value = -15
            self.assertFalse(_signal_owned_group(process, 15))
            process.wait.side_effect = __import__('subprocess').TimeoutExpired('child', 0.1)
            with self.assertRaises(PermissionError):
                _signal_owned_group(process, 15)
    def test_scope_interrupts_an_owned_stage(self):
        from m06_campaign import ProcessScope
        from concurrent.futures import ThreadPoolExecutor
        import time
        with tempfile.TemporaryDirectory() as d:
            root=Path(d);scope=ProcessScope()
            with ThreadPoolExecutor(max_workers=1) as pool:
                future=pool.submit(execute_process,[sys.executable,'-c','import time;time.sleep(60)'],root/'log',root,os.environ,30,scope)
                until=time.monotonic()+5
                while not scope.children and time.monotonic()<until:time.sleep(0.005)
                self.assertTrue(scope.children);scope.cancel();code,_=future.result(timeout=6)
            self.assertNotEqual(code,0);self.assertFalse(scope.children)
    def test_cancellation_before_registration_still_terminates(self):
        from m06_campaign import ProcessScope
        scope=ProcessScope();scope.cancel()
        with tempfile.TemporaryDirectory()as d:
            root=Path(d);code,timed=execute_process([sys.executable,'-c','import time;time.sleep(60)'],root/'log',root,os.environ,30,scope)
            self.assertTrue(timed);self.assertNotEqual(code,0);self.assertFalse(scope.children)

if __name__=='__main__':unittest.main()
