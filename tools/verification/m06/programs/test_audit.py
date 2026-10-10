import copy,hashlib,unittest
from audit_programs import audit
class EvidenceTests(unittest.TestCase):
    def sample(self):
        fixture={'name':'report','source':'source\n','outputs':{'report.html':'3c703e6f6b3c2f703e'},'inputs':{},'expected_stdout':'true\n'}
        def process(command,stdout=''):
            return {'command':command,'returncode':0,'stdout':stdout,'stderr':'','output_utf8_valid':True,'timed_out':False,'output_limited':False,'launch_error':None}
        steps=[process(['rava','check']),process(['rava','build']),process(['rava','reference'],'true\n'),process(['/tmp/relocated/program'],'true\n')]
        row={'case':'report','status':'passed','errors':[],'build_inputs_preserved':True,'source':fixture['source'],'source_sha256':hashlib.sha256(fixture['source'].encode()).hexdigest(),'expected_outputs':fixture['outputs'],'expected_inputs':{},'steps':steps,'native_magic':'cffaedfe','engines':{name:{'status':'passed','inputs_preserved':True,'process':copy.deepcopy(steps[index]),'inputs':{},'outputs':dict(fixture['outputs'])}for name,index in [('reference',2),('native',3)]}}
        report={'status':'passed','selected_cases':['report'],'counts':{'cases':1,'executions':2,'passed':1,'failed':0,'skipped':0},'results':[row]}
        return report,[fixture]
    def test_complete_evidence(self):
        r,c=self.sample();self.assertEqual(audit(r,c)['programs'],1)
    def test_missing_case(self):
        r,c=self.sample();r['results']=[]
        with self.assertRaises(ValueError):audit(r,c)
    def test_duplicate_case(self):
        r,c=self.sample();r['results']*=2
        with self.assertRaises(ValueError):audit(r,c)
    def test_false_success_exit(self):
        r,c=self.sample();r['results'][0]['steps'][2]['returncode']=1
        with self.assertRaises(ValueError):audit(r,c)
    def test_extra_output_file(self):
        r,c=self.sample();r['results'][0]['engines']['native']['outputs']['unexpected']='00'
        with self.assertRaises(ValueError):audit(r,c)
    def test_output_byte_changed(self):
        r,c=self.sample();r['results'][0]['engines']['native']['outputs']['report.html']=''
        with self.assertRaises(ValueError):audit(r,c)
    def test_wrong_source(self):
        r,c=self.sample();r['results'][0]['source']='different\n'
        with self.assertRaises(ValueError):audit(r,c)
    def test_missing_engine(self):
        r,c=self.sample();del r['results'][0]['engines']['native']
        with self.assertRaises(ValueError):audit(r,c)
if __name__=='__main__':unittest.main()
