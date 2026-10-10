"""Early allowlist selection cannot schedule native or resource operations."""
from pathlib import Path
import tempfile
import unittest
from m05_cases import Case, function
from m05_acceptance import corpus, Runner, file_hash
from m05_early import called_operations, select_cases


class EarlyTests(unittest.TestCase):
    def test_actual_operations_not_strings(self):
        self.assertEqual(called_operations('return call path(value: "call new cell(value: 1)") # call read file('),{'path'})

    def test_reject_resource_calls_and_unpublished_pure_calls(self):
        sources,_=corpus(1)
        selected,excluded=select_cases(sources,['path','round number'])
        self.assertTrue(selected)
        self.assertTrue(excluded)
        for case in selected:
            self.assertLessEqual(called_operations(case.source),{'path','round number','as natural','as number','size','index'})
            self.assertNotIn('call new cell',case.source)
            self.assertNotIn('call open stream',case.source)

    def test_duration_literals_and_pure_sequential_callback(self):
        cases=[Case('duration',function('return 18446744073709551616 seconds is 18446744073709551616 seconds')),
               Case('batch',function('return call process until imperfect(in: [], using: function process)',effects='State')),
               Case('cell',function('return call new cell(value: 1, using: authority)'))]
        selected,_=select_cases(cases,['process until imperfect'])
        self.assertEqual([case.name for case in selected],['duration','batch'])

    def test_pure_edges_keep_exact_boundaries_and_parse(self):
        from m05_pure_edges import pure_edge_cases
        from m05_acceptance import syntax_results
        cases=pure_edge_cases()
        self.assertEqual(len(cases),52)
        self.assertTrue(any(str(2**64) in case.source for case in cases))
        selected,_=select_cases(cases,['duration','instant','round number','approximate',
            'approximate add','approximately equal','encode utf8','decode utf8','path','civil time','calendar advance'])
        self.assertEqual(len(selected),len(cases))
        self.assertFalse(any(result['status']!='passed' for result in syntax_results(cases)))

    def test_unrecognized_call_and_existing_evidence_fail_closed(self):
        from m05_early import run
        case=Case('qualified',function('let p be call path(value: "x")\nreturn call Host.operation()'))
        selected,_=select_cases([case],['path'])
        self.assertEqual(selected,[])
        with tempfile.TemporaryDirectory() as folder:
            report=Path(folder)/'prepared.json';report.write_text('preserve')
            with self.assertRaisesRegex(ValueError,'already exists'):
                run(Path(folder),Path(folder)/'missing',report)
            self.assertEqual(report.read_text(),'preserve')

    def test_reference_runner_rejects_native_even_if_called(self):
        with tempfile.TemporaryDirectory() as folder:
            compiler=Path(folder)/'rava';compiler.write_bytes(b'compiler')
            runtime=Path(folder)/'runtime';runtime.write_bytes(b'runtime')
            runner=Runner(compiler,runtime,file_hash(compiler),file_hash(runtime),('reference',))
            with self.assertRaisesRegex(ValueError,'mode was not selected'):
                runner.run_case(Case('unit',function('return true')),'native')


if __name__=='__main__': unittest.main()
