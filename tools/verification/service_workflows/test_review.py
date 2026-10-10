import copy,unittest
from cases import source_cases,PREFIX
from review import valid_labels
class Corpus(unittest.TestCase):
    def test_unique_exact_inventory(self):
        rows=source_cases();self.assertEqual(len(rows),32);self.assertEqual(len({r['name'] for r in rows}),32)
    def test_fixed_execution_inventory(self):
        rows=source_cases();self.assertEqual(sum(r['execute'] for r in rows),6);self.assertTrue(all(r['diagnostic'] is None and r['stdout']=='true\n' for r in rows if r['execute']))
    def test_diagnostics_are_semantic(self):
        self.assertEqual({r['diagnostic'] for r in source_cases()},{None,'E_EFFECT','E_TYPE','E_UNCONSUMED_RESULT'})
    def test_unicode_prefix(self):
        self.assertTrue(all(r['source'].startswith(PREFIX) for r in source_cases()))
    def test_every_fixture_has_entry(self):
        self.assertTrue(all(r['source'].count('def main(')==1 for r in source_cases()))
    def test_effect_failures_change_the_declared_interface(self):
        rows={r['name']:r for r in source_cases()};good=rows['complete-typed-service-workflow']['source']
        self.assertIn('because WorkflowIssue requires [Network, FileWrite]',good)
        self.assertIn('because WorkflowIssue requires [FileWrite]',rows['workflow-network-effect']['source'])
        self.assertIn('because WorkflowIssue requires [Network]',rows['workflow-filewrite-effect']['source'])
    def test_positions_and_line_endings(self):
        for ending in ['\n','\r\n','\r']:
            raw=('🦉e\u0301'+ending+'abc').encode();start=len(('🦉e\u0301'+ending).encode());doc={'diagnostics':[{'labels':[{'start':start,'end':start+1,'line':2,'column':1,'utf16_column':1}]}]};self.assertTrue(valid_labels(raw,doc));bad=copy.deepcopy(doc);bad['diagnostics'][0]['labels'][0]['column']=2;self.assertFalse(valid_labels(raw,bad))
    def test_mid_codepoint_rejected(self):
        raw='🦉abc'.encode();doc={'diagnostics':[{'labels':[{'start':1,'end':2,'line':1,'column':1,'utf16_column':1}]}]};self.assertFalse(valid_labels(raw,doc))
if __name__=='__main__':unittest.main()
