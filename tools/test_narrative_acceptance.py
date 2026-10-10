"""Test the narrative runner and fixture contracts independently of Rust."""
from pathlib import Path
import random
import tempfile
import unittest
from unittest.mock import patch
from functional_oracle import check_spec
from native_qualification import SEED, source_case, ProcessResult
from narrative_acceptance import NarrativeQualification
from narrative_cases import all_cases, PROFILE
from narrative_generated import generated_case
from narrative_boundaries import runtime_cases, data_runtime_cases


class NarrativeAcceptanceTests(unittest.TestCase):
    def runner(self,path):
        return NarrativeQualification(path/'compiler',path/'runtime',path/'report.json',profile=PROFILE,
            generated=0,malformed=0,seed=SEED,timeout=2,static_only=True)

    def test_unique_case_names_and_expectations(self):
        cases=all_cases()
        self.assertGreaterEqual(len(cases),300)
        self.assertEqual(len(cases),len({case.name for case in cases}))
        for case in cases:
            self.assertNotEqual(case.output is None,case.diagnostic is None,case.name)
            self.assertTrue(case.rules,case.name)

    def test_fixed_and_budget_cases_follow_canonical_grammar(self):
        parser=check_spec.create_parser()
        for case in [*all_cases(),*runtime_cases(),*data_runtime_cases()]:
            text=case.source.decode() if isinstance(case.source,bytes) else case.source
            with self.subTest(name=case.name):check_spec.parse_source(parser,text)

    def test_generators_are_deterministic_and_canonical(self):
        parser=check_spec.create_parser();first=random.Random(SEED);second=random.Random(SEED)
        for index in range(84):
            a=generated_case(first,index);b=generated_case(second,index)
            self.assertEqual(a,b)
            check_spec.parse_source(parser,a[0].source.decode())

    def test_unknown_case_filter_reports_error(self):
        with tempfile.TemporaryDirectory() as folder:
            path=Path(folder);(path/'compiler').touch();(path/'runtime').touch()
            runner=self.runner(path);runner.case_filter='no-such-case-name'
            with self.assertRaisesRegex(ValueError,'filter'):runner.run()

    def test_complete_runner_configuration(self):
        runner=self.runner(Path('.'))
        self.assertEqual(runner.profile,PROFILE)
        self.assertTrue(runner.static_only)
        self.assertFalse(runner.reference)
        self.assertFalse(runner.boundaries)
        self.assertEqual(runner.generated,0)

    def test_negative_json_on_stderr_is_checked(self):
        with tempfile.TemporaryDirectory() as folder:
            path=Path(folder);runner=self.runner(path);runner.root=path
            response=ProcessResult(['fake'],1,'','{"success":false,"diagnostics":[{"code":"E_TYPE"}]}',0.1,False,False)
            with patch.object(runner,'invoke',return_value=response):
                runner.check_only(source_case('negative','def main() ret Int =\n  return true\n',profile=PROFILE,diagnostic='E_TYPE'))
            self.assertEqual(runner.results[0]['status'],'passed')

    def test_wrong_diagnostic_is_a_failed_test(self):
        with tempfile.TemporaryDirectory() as folder:
            path=Path(folder);runner=self.runner(path);runner.root=path
            response=ProcessResult(['fake'],1,'','{"success":false,"diagnostics":[{"code":"E_SCOPE"}]}',0.1,False,False)
            with patch.object(runner,'invoke',return_value=response):
                runner.check_only(source_case('negative','bad',profile=PROFILE,diagnostic='E_TYPE'))
            self.assertEqual(runner.results[0]['status'],'failed')

    def test_positive_json_requires_success(self):
        with tempfile.TemporaryDirectory() as folder:
            path=Path(folder);runner=self.runner(path);runner.root=path
            response=ProcessResult(['fake'],0,'{"success":false}','',0.1,False,False)
            with patch.object(runner,'invoke',return_value=response):
                runner.check_only(source_case('positive','ok',profile=PROFILE,output='42\n'))
            self.assertEqual(runner.results[0]['status'],'failed')


if __name__=='__main__':unittest.main()
