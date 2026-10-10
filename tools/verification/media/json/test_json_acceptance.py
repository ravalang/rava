"""Independent review fixture and exact-oracle checks."""
import json
from fractions import Fraction
import unittest
from json_acceptance import cases,canonical,parse_json,shape,string,output_problem,Case
class JsonOracleTests(unittest.TestCase):
    def test_exact_numeric_reading(self):
        self.assertEqual(parse_json('0.1'),Fraction(1,10))
        self.assertEqual(parse_json('12345678901234567890.001'),Fraction(12345678901234567890001,1000))
    def test_decoded_duplicate_keys(self):
        for text in ['{"a":1,"a":2}','{"a":1,"\\u0061":2}']:
            with self.assertRaises(ValueError):parse_json(text)
    def test_invalid_scalar_and_nonfinite(self):
        for text in ['"\\ud800"','"\\udc00"','NaN','Infinity']:
            with self.assertRaises(ValueError):parse_json(text)
        self.assertEqual(parse_json('"\\ud83d\\ude00"'),'😀')
    def test_object_order_and_number_type(self):
        self.assertNotEqual(shape(parse_json('{"b":1,"a":2}')),shape(parse_json('{"a":2,"b":1}')))
        self.assertNotEqual(shape(parse_json('true')),shape(parse_json('1')))
        self.assertEqual(shape(canonical(parse_json('{"b":1,"a":2}'))),shape(parse_json('{"a":2,"b":1}')))
    def test_case_names_and_expected_json(self):
        collection=cases();self.assertEqual(len(collection),len({c.name for c in collection}))
        self.assertGreater(len(collection),70)
        for c in collection:
            self.assertNotEqual(c.expected is None,c.diagnostic is None,c.name)
            if c.json_output:parse_json(c.expected)
    def test_rava_string_encoding(self):
        self.assertEqual(string('\b\f\x00'),r'"\u{8}\u{c}\u{0}"')
        self.assertEqual(string('"\n'),r'"\"\n"')
    def test_comparison_detects_output_changes(self):
        c=Case('sample','','{"a":0.1}',json_output=True)
        self.assertEqual(output_problem('{"a":0.10}\n',c),'')
        self.assertTrue(output_problem('{"a":0.1000001}\n',c))
        self.assertTrue(output_problem('{"a":true}\n',c))
    def test_package_manifest_includes_required_grants(self):
        from json_acceptance import package_cases
        for name, files, _ in package_cases():
            self.assertIn('\n[grants]\n',files['rava.toml'],name)
            self.assertIn('[project]\n',files['rava.toml'],name)
            self.assertIn('\n[modules]\n',files['rava.toml'],name)

    def test_original_byte_offsets(self):
        for c in cases(0):
            if c.token_offset is not None:self.assertEqual(c.source.encode()[c.token_offset:c.token_offset+len(c.token)],c.token.encode())
class RunnerContractTests(unittest.TestCase):
    def run_mock(self, expected_output='null\n', check_code=0, check_success=True, native=False):
        import tempfile
        from pathlib import Path
        from unittest.mock import patch
        from native_qualification import ProcessResult
        from json_acceptance import main
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);compiler=root/'rava';runtime=root/'runtime.a'
            compiler.write_bytes(b'compiler');runtime.write_bytes(b'runtime')
            report=root/'report.json'
            def command(args,**kwargs):
                args=list(map(str,args))
                if 'check' in args:return ProcessResult(args,check_code,json.dumps({'success':check_success,'diagnostics':[]}), '',.001)
                if 'reference' in args:return ProcessResult(args,0,json.dumps({'success':True,'output':expected_output}), '',.001)
                if 'build' in args:
                    Path(args[args.index('-o')+1]).write_bytes(b'\x7fELFtest')
                    return ProcessResult(args,0,'','',.001)
                return ProcessResult(args,0,expected_output,'',.001)
            args=['--compiler',str(compiler),'--runtime',str(runtime),'--report',str(report),'--generated','0','--case','literal_null']
            if native:args.append('--native')
            with patch('json_acceptance.run_command',side_effect=command):status=main(args)
            return status,json.loads(report.read_text())
    def test_passing_reference_case(self):
        code,report=self.run_mock();self.assertEqual(code,0);self.assertEqual(report['counts'],{'passed':1,'failed':0,'skipped':0})
    def test_output_mismatch_fails(self):
        code,report=self.run_mock(expected_output='false\n');self.assertEqual(code,1);self.assertEqual(report['counts']['failed'],1)
    def test_success_flag_cannot_hide_process_failure(self):
        code,report=self.run_mock(check_code=1);self.assertEqual(code,1)
    def test_wrong_success_flag_fails(self):
        code,report=self.run_mock(check_success=False);self.assertEqual(code,1)
    def test_native_case_executes_four_checked_steps(self):
        code,report=self.run_mock(native=True);self.assertEqual(code,0);self.assertEqual(len(report['results'][0]['processes']),4)

if __name__=='__main__':unittest.main()
