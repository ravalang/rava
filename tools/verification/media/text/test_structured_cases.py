import unittest
from structured_cases import paragraphs,plain,cases
class ModelTests(unittest.TestCase):
    def test_empty_structures(self):
        self.assertEqual(paragraphs({'blocks':[]}),[])
        self.assertEqual(paragraphs({'blocks':[('paragraph',[])]}),[''])
        self.assertEqual(plain({'blocks':[('paragraph',[]),('paragraph',[])]}),'\n\n')
    def test_sections_add_no_separate_separator(self):
        doc={'blocks':[('section',{'blocks':[]}),('paragraph',[('literal','a')]),('section',{'blocks':[('paragraph',[('literal','b')])]}),('section',{'blocks':[]})]}
        self.assertEqual(plain(doc),'a\n\nb')
    def test_nested_spans_and_linebreaks(self):
        doc={'blocks':[('paragraph',[('literal','a'),('span',[('break',),('literal','b')]),('literal','c')])]}
        self.assertEqual(plain(doc),'a\nbc')
    def test_metadata_is_not_projected(self):
        self.assertEqual(plain({'language':'pt','annotations':['note'],'provenance':['source'],'blocks':[('paragraph',[('literal','content')])]}),'content')
    def test_generated_determinism(self):
        self.assertEqual(cases(),cases());self.assertEqual(len(cases()),len({x['name'] for x in cases()}))
if __name__=='__main__':unittest.main()
