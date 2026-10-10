import unittest
from pathlib import Path
from qualify_tasks import expected_cases,validate_tasks,STACK_CASE
class TaskQualificationTests(unittest.TestCase):
    def rows(self):return [{'case':name,'engine':engine,'output':'true\n','status':'passed','source_sha256':'a'*64}for name,engines in self.expected().items()for engine in engines]
    def expected(self):return {'ordinary':{'native','reference'},STACK_CASE:{'native'}}
    def test_complete_counts(self):self.assertEqual(validate_tasks(self.rows(),self.expected())['executions'],3)
    def test_missing_or_duplicate_execution(self):
        rows=self.rows()
        for bad in [rows[:-1],rows+[rows[0]]]:
            with self.assertRaises(ValueError):validate_tasks(bad,self.expected())
    def test_wrong_result_or_engine(self):
        for field,value in [('status','failed'),('output','false\n'),('engine','mock'),('source_sha256','')]:
            rows=self.rows();rows[0][field]=value
            with self.assertRaises(ValueError):validate_tasks(rows,self.expected())
    def test_source_mismatch(self):
        rows=self.rows();rows[1]['source_sha256']='b'*64
        with self.assertRaises(ValueError):validate_tasks(rows,self.expected())
    def test_source_declares_every_fixed_scenario(self):
        cases=expected_cases(Path(__file__).resolve().parent.parent);self.assertEqual(len(cases),20);self.assertEqual(sum(map(len,cases.values())),39)
        for name in ('compiled_patterns_and_replacements_survive_task_snapshots','url_header_and_cookie_values_survive_task_snapshots'):
            self.assertEqual(cases[name],{'native','reference'})
if __name__=='__main__':unittest.main()
