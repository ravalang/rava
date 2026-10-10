"""M04 fixture and runner verification without a Rust build."""
from dataclasses import replace
from contextlib import redirect_stdout
import io
import hashlib
import json
import os
from pathlib import Path
import random
import tempfile
import unittest
from unittest.mock import patch
from functional_oracle import check_spec
from native_qualification import ProcessResult
from package_cases import all_package_cases, generated_package, manifest, PackageCase
from package_acceptance import materialize, safe_path, tree_snapshot, json_report, check_diagnostic, PackageQualification


class PackageAcceptanceTests(unittest.TestCase):
    def test_unique_names_and_modes(self):
        cases=all_package_cases()
        self.assertEqual(len(cases),len({c.name for c in cases}))
        self.assertGreaterEqual(len(cases),150)
        for case in cases:
            with self.subTest(name=case.name):
                self.assertIn(case.manifest_path,case.files)
                self.assertTrue(case.rules)
                self.assertFalse(case.diagnostic is not None and case.output is not None)
                self.assertIn(case.phase,['check','run'])

    def test_package_source_files_follow_canonical_grammar(self):
        parser=check_spec.create_parser()
        for case in all_package_cases():
            for name,text in case.files.items():
                if name.endswith('.rava') and case.syntax_valid:
                    with self.subTest(case=case.name,path=name):check_spec.parse_source(parser,text)

    def test_generated_packages_are_deterministic_and_canonical(self):
        first=random.Random(20260919);second=random.Random(20260919);parser=check_spec.create_parser()
        for index in range(35):
            case=generated_package(first,index)
            self.assertEqual(case,generated_package(second,index));self.assertIsNotNone(case.output)
            for path,text in case.files.items():
                if path.endswith('.rava'):check_spec.parse_source(parser,text)

    def test_manifest_is_deterministic_and_keeps_explicit_empty_grants(self):
        text=manifest({'Application':'Application.rava','Library':'sub/library.rava'})
        self.assertEqual(text,manifest({'Application':'Application.rava','Library':'sub/library.rava'}))
        self.assertIn('[grants]\n',text);self.assertIn('language = "0.0.1"',text)

    def test_materialized_files_preserve_original_bytes_and_links(self):
        selected=[case for case in all_package_cases() if case.symlinks or case.hardlinks or case.external_files]
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory)
            for index,case in enumerate(selected):
                package,before=materialize(root/str(index),case)
                self.assertEqual(tree_snapshot(package.parent),before)
                for name,text in case.files.items():self.assertEqual((package/name).read_bytes(),text.encode())
                for name,target in case.symlinks:self.assertEqual(os.readlink(package/name),target)
                for name,target in case.hardlinks:self.assertEqual((package/name).stat().st_ino,(package/target).stat().st_ino)

    def test_fixture_paths_cannot_write_outside_owned_parent(self):
        with tempfile.TemporaryDirectory() as directory:
            for name in ['../outside','/tmp/outside','a/../../outside','bad\x00name','']:
                with self.assertRaises(ValueError):safe_path(Path(directory),name)
            malicious=PackageCase('bad',{'rava.toml':'x'},symlinks=(('escape','../../outside'),))
            with self.assertRaises(ValueError):materialize(Path(directory)/'test',malicious)

    def test_materialization_requires_an_absent_case_root(self):
        with tempfile.TemporaryDirectory() as directory:
            with self.assertRaises(FileExistsError):materialize(Path(directory),all_package_cases()[0])

    def test_failure_response_requires_json_diagnostic_and_matching_exit(self):
        good=ProcessResult(['fake'],1,'',json.dumps({'success':False,'diagnostics':[{'code':'E_TYPE'}]}),0)
        self.assertEqual(json_report(good,1)[1],'')
        for changed in [replace(good,returncode=0),replace(good,stdout='extra'),replace(good,stderr='text'),replace(good,stderr='[]'),replace(good,stderr='{"success":true,"diagnostics":[]}'),replace(good,stderr='{"success":false,"diagnostics":[]}'),replace(good,timed_out=True),replace(good,output_utf8_valid=False)]:
            self.assertTrue(json_report(changed,1)[1])

    def test_success_response_requires_consistent_success_and_diagnostics(self):
        good=ProcessResult(['fake'],0,'{"success":true,"diagnostics":[]}','',0)
        self.assertEqual(json_report(good,0)[1],'')
        for text in ['{"success":false,"diagnostics":[]}','{"success":true}','null']:
            self.assertTrue(json_report(replace(good,stdout=text),0)[1])

    def test_imported_diagnostic_checks_original_path_and_byte_span(self):
        text='# café 😀\r\ndef wrong() ret Int =\r\n  return true\r\n'
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);path=root/'Library.rava';path.write_bytes(text.encode())
            case=PackageCase('wrong',{'Library.rava':text},diagnostic='E_TYPE',diagnostic_file='Library.rava',diagnostic_token='true')
            offset=text.encode().index(b'true')
            diag={'code':'E_TYPE','source':str(path),'labels':[{'primary':True,'start':offset,'end':offset+4}]}
            self.assertEqual(check_diagnostic(case,{'diagnostics':[diag]},root),'')
            bad=dict(diag,source=str(root/'Application.rava'));self.assertTrue(check_diagnostic(case,{'diagnostics':[bad]},root))
            bad=dict(diag,labels=[{'primary':True,'start':offset-2,'end':offset+4}]);self.assertTrue(check_diagnostic(case,{'diagnostics':[bad]},root))
            self.assertTrue(check_diagnostic(case,{'diagnostics':[dict(diag,code='E_PARSE')]},root))

    def test_runner_rejects_wrong_error_instead_of_counting_rejection(self):
        case=next(c for c in all_package_cases() if c.name=='private_function_access')
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);runner=PackageQualification(root/'compiler',root/'runtime',root/'report.json',profile='m04-packages',timeout=1,seed=1,generated=0,malformed=0);runner.root=root
            response=ProcessResult(['fake'],1,'','{"success":false,"diagnostics":[{"code":"E_PARSE"}]}',0)
            with patch.object(runner,'invoke',return_value=response),redirect_stdout(io.StringIO()):runner.package_case(case)
            self.assertEqual(runner.results[0]['status'],'failed');self.assertIn('expected diagnostic',runner.results[0]['detail'])

    def test_readonly_commands_cannot_implicitly_create_a_lock(self):
        case=all_package_cases()[0]
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);runner=PackageQualification(root/'compiler',root/'runtime',root/'report.json',profile='m04-packages',timeout=1,seed=1,generated=0,malformed=0);runner.root=root
            def create_lock(args):
                Path(args[2]).with_name('rava.lock').write_text('unexpected')
                return ProcessResult(['fake'],0,'{"success":true,"diagnostics":[]}','',0)
            with patch.object(runner,'invoke',side_effect=create_lock),redirect_stdout(io.StringIO()):runner.package_case(case)
            self.assertEqual(runner.results[0]['status'],'failed');self.assertIn('implicit lock',runner.results[0]['detail'])

if __name__=='__main__':unittest.main()
