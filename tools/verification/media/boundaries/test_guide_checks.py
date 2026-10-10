import unittest
from verify_guides import driver,outcome_html,cases
class GuideCheckTests(unittest.TestCase):
    def test_successful_outcome(self):
        c=driver.Case('x','',expected='<p>x &amp; y</p>',mode='outcome-html')
        self.assertEqual(outcome_html('perfect("<p>x &amp; y</p>")\n',c),'')
    def test_outcome_failure_rejected(self):
        self.assertNotEqual(outcome_html('imperfect(FormatIssue.UnsafeUrl)\n',driver.Case('x','',expected='<p>x</p>',mode='outcome-html')),'')
    def test_wrong_content_rejected(self):
        self.assertNotEqual(outcome_html('perfect("<p>wrong</p>")\n',driver.Case('x','',expected='<p>x</p>',mode='outcome-html')),'')
    def test_document_count(self):self.assertEqual(len(cases()),5)
if __name__=='__main__':unittest.main()
