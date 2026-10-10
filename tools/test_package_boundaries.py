"""Check bounded fixtures independently of runtime availability."""
import unittest
import tempfile
from pathlib import Path
from contextlib import redirect_stdout
import io
from unittest.mock import patch
from native_qualification import ProcessResult
from package_boundary_qualification import BoundaryQualification
from functional_oracle import check_spec
from package_boundaries import once_only_case,once_only_limits,budget_cases,extra_source_cases

class PackageBoundaryTests(unittest.TestCase):
    def test_initialization_budget_case_is_canonical(self):
        parser=check_spec.create_parser();case=once_only_case()
        self.assertEqual(case.output,'256000\n')
        for path,source in case.files.items():
            if path.endswith('.rava'):check_spec.parse_source(parser,source)
        self.assertEqual(case.files['Application.rava'].count('call L.read()'),64)
        self.assertEqual(once_only_limits()['RAVA_MAX_STEPS'],'300000')

    def test_module_budget_fixture_exceeds_limit_by_one(self):
        cases=budget_cases();self.assertEqual(len(cases),1)
        self.assertEqual(sum(path.endswith('.rava') for path in cases[0].files),257)
        self.assertEqual(cases[0].diagnostic,'E_LIMIT')

    def test_extra_sources_have_independent_parse_expectations(self):
        parser=check_spec.create_parser()
        for case in extra_source_cases():
            for path,source in case.files.items():
                if not path.endswith('.rava'):continue
                with self.subTest(case=case.name,path=path):
                    if case.syntax_valid:check_spec.parse_source(parser,source)
                    else:
                        with self.assertRaises(Exception):check_spec.parse_source(parser,source)

    def test_special_input_timeout_is_a_failed_boundary(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory)
            runner=BoundaryQualification(root/'compiler',root/'runtime',root/'report.json',profile='m04-packages',timeout=1,seed=1,generated=0,malformed=0)
            runner.root=root
            result=ProcessResult(['fake'],None,'','',1,timed_out=True)
            with patch.object(runner,'invoke',return_value=result),redirect_stdout(io.StringIO()):runner.named_pipe('rava.toml')
            self.assertEqual(runner.results[0]['status'],'failed')
            self.assertIn('timeout',runner.results[0]['detail'])

    def test_malformed_input_must_receive_structured_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory)
            runner=BoundaryQualification(root/'compiler',root/'runtime',root/'report.json',profile='m04-packages',timeout=1,seed=1,generated=0,malformed=0)
            runner.root=root
            result=ProcessResult(['fake'],1,'','{"success":false,"diagnostics":[{"code":"E_MANIFEST"}]}',0)
            with patch.object(runner,'invoke',return_value=result):runner.input_test('bad',b'[')
            self.assertEqual(runner.results[0]['status'],'passed')
            self.assertEqual(runner.results[0]['diagnostic_codes'],['E_MANIFEST'])

if __name__=='__main__':unittest.main()
