"""The review harness distinguishes diagnostics, limits and malformed reports."""
import unittest
from native_qualification import ProcessResult
from resource_review_qualification import checked_diagnostic

class ResourceHarnessTests(unittest.TestCase):
    def result(self,code=1,stderr='{"success":false,"diagnostics":[{"code":"E_TYPE"}]}',**kwargs):
        return ProcessResult(['rava','check'],code,'',stderr,0.01,**kwargs)

    def test_expected_diagnostic(self):
        self.assertEqual(checked_diagnostic(self.result(),'E_TYPE'),'')

    def test_unavailable_is_not_a_passing_type_check(self):
        self.assertNotEqual(checked_diagnostic(self.result(stderr='{"success":false,"diagnostics":[{"code":"E_UNAVAILABLE"}]}'),'E_TYPE'),'')

    def test_source_acceptance_fails_negative_case(self):
        self.assertNotEqual(checked_diagnostic(self.result(code=0),'E_TYPE'),'')

    def test_malformed_diagnostics_fail(self):
        for value in ['{}','invalid','{"success":true,"diagnostics":[]}']:
            self.assertNotEqual(checked_diagnostic(self.result(stderr=value),'E_TYPE'),'')

    def test_timeout_cannot_serve_as_source_rejection(self):
        self.assertNotEqual(checked_diagnostic(self.result(timed_out=True),'E_TYPE'),'')

if __name__=='__main__':unittest.main()
