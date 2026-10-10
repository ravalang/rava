"""Self-tests for bounded execution, expected results and qualification records."""
from dataclasses import replace
from contextlib import redirect_stderr
import io
from pathlib import Path
import os
import sys
import tempfile
import unittest
from unittest.mock import patch
from native_qualification import ProcessResult,run_command
from m05_acceptance import *
from m05_cases import generated_cases


class HarnessTests(unittest.TestCase):
    def test_wrong_outputs_exits_and_diagnostics(self):
        good=ProcessResult(['test'],0,'true\n','',0)
        self.assertEqual(validate_output(good,'true\n'),'')
        for changed in (replace(good,stdout='false\n'),replace(good,stderr='unexpected'),
                        replace(good,returncode=70),replace(good,timed_out=True),
                        replace(good,output_limited=True),replace(good,output_utf8_valid=False),
                        replace(good,launch_error='missing')):
            self.assertTrue(validate_output(changed,'true\n'))
        negative=replace(good,returncode=1,stdout='',stderr=json.dumps({'success':False,'diagnostics':[{'code':'E_RESOURCE'}]}))
        self.assertEqual(validate_diagnostic(negative,'E_RESOURCE'),'')
        for text in ('E_TYPE','E_RESOURCE_EXTRA','no errors','E_PARSE E_RESOURCE',
                     json.dumps({'success':False,'diagnostics':[{'code':'E_PARSE'},{'code':'E_RESOURCE'}]})):
            self.assertTrue(validate_diagnostic(replace(negative,stderr=text),'E_RESOURCE'))
        self.assertTrue(validate_diagnostic(replace(negative,returncode=0),'E_RESOURCE'))

    def test_missing_duplicate_and_extra_results(self):
        complete_results(['a'],[dict(name='a',status='passed')])
        for results in ([],[dict(name='b',status='passed')],[dict(name='a',status='passed')]*2,
                        [dict(name='a',status='skipped')]):
            with self.assertRaises(ValueError): complete_results(['a'],results)

    def test_bounded_processes(self):
        result=run_command([sys.executable,'-c','import sys; sys.exit(7)'],timeout=1)
        self.assertEqual(result.returncode,7)
        self.assertTrue(validate_output(result,''))
        flood=run_command([sys.executable,'-c','import os\nwhile True: os.write(1,b"x"*65536)'],timeout=2,max_capture=4096)
        self.assertTrue(flood.output_limited)
        self.assertLessEqual(len(flood.stdout),4096)
        invalid=run_command([sys.executable,'-c','import os; os.write(1,b"\\xff")'],timeout=1)
        self.assertFalse(invalid.output_utf8_valid)

    def test_blocked_fifo_supervised(self):
        with tempfile.TemporaryDirectory(prefix='m05-fifo-selftest-') as folder:
            fifo=Path(folder)/'owned-fifo';os.mkfifo(str(fifo))
            result=run_command([sys.executable,'-c','import sys; open(sys.argv[1],"rb").read()',fifo],timeout=.15)
            self.assertTrue(result.timed_out)
            self.assertLess(result.duration_seconds,2)

    def test_deterministic_generated_corpus(self):
        self.assertEqual(generated_cases(12,42),generated_cases(12,42))
        self.assertNotEqual(generated_cases(12,42),generated_cases(12,43))
        cases=generated_cases(12)
        self.assertEqual(len(cases),24)
        self.assertEqual(sum(case.diagnostic_key is not None for case in cases),12)
        with self.assertRaises(ValueError): generated_cases(-1)

    def test_canonical_parser_all_fixed_and_generated(self):
        sources,resources=corpus(4)
        results=syntax_results(sources+[item.case for item in resources])
        failed=[(result['name'],result.get('detail')) for result in results if result['status']!='passed']
        self.assertEqual(failed,[])
        self.assertGreater(len(results),350)

    def test_changed_frozen_pair(self):
        with tempfile.TemporaryDirectory(prefix='m05-pair-') as folder:
            compiler=Path(folder)/'compiler';compiler.write_bytes(b'compiler')
            runtime=Path(folder)/'runtime';runtime.write_bytes(b'runtime')
            runner=Runner(compiler,runtime,file_hash(compiler),file_hash(runtime),('reference',))
            runtime.write_bytes(b'changed')
            with self.assertRaisesRegex(ValueError,'hash changed'): runner.verify_pair()

    def test_structured_diagnostic_original_byte_spans(self):
        with tempfile.TemporaryDirectory(prefix='m05-span-') as folder:
            source=Path(folder)/'source.rava';source.write_text('# ação 🙂\nreturn true\n')
            data=source.read_bytes();offset=data.index(b'true')
            diagnostic=dict(code='E_TYPE',source=str(source),labels=[dict(primary=True,start=offset,end=offset+4)])
            report=dict(success=False,diagnostics=[diagnostic])
            observed=ProcessResult(['check'],1,json.dumps(report),'',0)
            self.assertEqual(validate_source_diagnostic(observed,'E_TYPE',source),'')
            diagnostic['labels'][0]['end']=len(data)+1
            self.assertTrue(validate_source_diagnostic(replace(observed,stdout=json.dumps(report)),'E_TYPE',source))
            diagnostic['labels'][0].update(start=4,end=5)
            self.assertTrue(validate_source_diagnostic(replace(observed,stdout=json.dumps(report)),'E_TYPE',source))
            diagnostic['source']=str(source.parent/'wrong.rava')
            self.assertTrue(validate_source_diagnostic(replace(observed,stdout=json.dumps(report)),'E_TYPE',source))

    def test_host_scenario_integrity(self):
        from m05_host_cases import host_cases
        scenarios=host_cases()
        self.assertEqual(len(scenarios),len({case['name'] for case in scenarios}))
        for case in scenarios:
            self.assertTrue(case['rules']);self.assertTrue(case['setup']);self.assertTrue(case['expected'])
        self.assertEqual(scenarios,host_cases())

    def test_contract_binding_drift_rejected(self):
        from m05_bindings import REQUIRED_OPERATIONS, REQUIRED_FIELDS, verify_contract
        contract=dict(operations=[dict(name=name,parameters=[[label,'T'] for label in labels])
                                  for name,labels in REQUIRED_OPERATIONS.items()],
                      types=[dict(name=name,fields=[[field,'T'] for field in fields])
                             for name,fields in REQUIRED_FIELDS.items()], notes=['jiff-tzdb-0.1.8'])
        self.assertEqual(verify_contract(contract),[])
        contract['operations'][0]['parameters'][0][0]='wrong'
        self.assertTrue(verify_contract(contract))
        contract['notes']=[]
        self.assertIn('pinned calendar version is absent or changed',verify_contract(contract))

    def test_native_requires_schedule(self):
        with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            main(['--mode','both','--report','unused.json'])

    def test_runner_rejects_fake_success_no_artifact(self):
        with tempfile.TemporaryDirectory(prefix='m05-fake-') as folder:
            compiler=Path(folder)/'compiler';compiler.write_bytes(b'compiler')
            runtime=Path(folder)/'runtime';runtime.write_bytes(b'runtime')
            runner=Runner(compiler,runtime,file_hash(compiler),file_hash(runtime))
            case=Case('fake','def main() ret Bool =\n  return true\n')
            with patch.object(runner,'invoke',return_value=ProcessResult(['fake'],0,'','',0)):
                result=runner.run_case(case,'native')
            self.assertEqual(result['status'],'failed')
            self.assertIn('no executable',result['detail'])

    def test_unbound_diagnostic_is_pending(self):
        with tempfile.TemporaryDirectory(prefix='m05-binding-') as folder:
            compiler=Path(folder)/'compiler';compiler.write_bytes(b'compiler')
            runtime=Path(folder)/'runtime';runtime.write_bytes(b'runtime')
            runner=Runner(compiler,runtime,file_hash(compiler),file_hash(runtime))
            case=Case('negative','',None,diagnostic_key='resource')
            self.assertEqual(runner.run_case(case,'reference')['status'],'pending')


class FinalM05BindingTests(unittest.TestCase):
    def test_stream_lifecycle_declares_the_published_effect_upper_bound(self):
        from m05_resources import stream_cases, lifecycle_cases
        for case in stream_cases()+lifecycle_cases():
            self.assertNotIn('requires [State]', case.source, case.name)
            self.assertIn('requires [FileRead, State]', case.source, case.name)

    def test_owner_comparison_and_result_diagnostics_are_distinct(self):
        from m05_resources import stream_cases
        cases={case.name:case for case in stream_cases()}
        for name in ['stream_set_rejected','stream_comparison_rejected']:
            self.assertEqual(cases[name].diagnostic,'E_TYPE')
        self.assertEqual(cases['stream_unconsumed_outcome'].diagnostic,'E_UNCONSUMED_RESULT')
        self.assertEqual(cases['stream_double_close'].diagnostic_key,'resource')

    def test_json_checks_retain_their_later_semantic_contract(self):
        cases=[case for case in fixed_cases() if case.name.startswith('opaque_serialize_')]
        self.assertEqual(len(cases),5)
        for case in cases:
            self.assertEqual(case.diagnostic,'E_UNAVAILABLE')
            self.assertEqual(case.verification_layer,'availability')
            self.assertEqual(case.later_milestone,'M06')
            self.assertEqual(case.later_diagnostic,'E_TYPE')


if __name__=='__main__': unittest.main()
