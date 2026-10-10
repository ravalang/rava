"""Canonical source and independent tree-oracle checks for tagged variants."""
from pathlib import Path
import random
import sys
import unittest
from variant_payload_qualification import selected_cases,generated_tree,diagnostic_cases,runtime_cases,SEED

class VariantFixtures(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0,str(Path(__file__).resolve().parent.parent/'docs/spec/v0.1/tools'))
        import check_spec
        cls.reference=check_spec;cls.parser=check_spec.create_parser()

    def test_unique_names_and_outcomes(self):
        cases=selected_cases();self.assertEqual(len(cases),len({c.name for c in cases}))
        for case in cases:
            self.assertNotEqual(case.output is None,case.diagnostic is None,case.name)
            self.assertTrue(case.rules)

    def test_canonical_sources(self):
        errors=(self.reference.gp.UnexpectedInput,self.reference.gp.DedentError,self.reference.LexicalError)
        for case in selected_cases():
            with self.subTest(name=case.name):
                if case.diagnostic=='E_PARSE':
                    with self.assertRaises(errors):self.reference.parse_source(self.parser,case.source.decode())
                else:self.reference.parse_source(self.parser,case.source.decode())

    def test_generated_tree_sources(self):
        rng=random.Random(SEED)
        for i in range(256):
            generated=generated_tree(rng,i)
            tree=self.reference.parse_source(self.parser,generated.case.source.decode())
            self.assertEqual(generated.case.output,f'{generated.total}\n')
            self.assertGreaterEqual(generated.leaves,1)
            values=[]
            for construct in tree.find_data('construction'):
                constructor=construct.children[0]
                if str(constructor.children[0].children[0])=='Tree.Leaf':
                    value=construct.children[1]
                    values.append(-int(str(value.children[0])) if getattr(value,'data',None)=='negate' else int(str(value)))
            self.assertEqual(sum(values),generated.total)
            self.assertEqual(len(values),generated.leaves)

    def test_runtime_and_diagnostic_sources(self):
        for name,source,code,token in diagnostic_cases():
            with self.subTest(name=name):
                self.assertIn(token,source.encode());self.reference.parse_source(self.parser,source)
        for name,source,limits,status,output,message in runtime_cases():
            with self.subTest(name=name):
                self.reference.parse_source(self.parser,source);self.assertTrue(all(int(value)>0 for value in limits.values()))
                self.assertIn(status,[0,70])

    def test_reserved_capability_names_are_not_reused_by_variant_fixtures(self):
        for case in selected_cases():
            with self.subTest(name=case.name):
                self.assertNotIn(b'type State is either',case.source)
        for name,source,limits,status,output,message in runtime_cases():
            with self.subTest(name=name):
                self.assertNotIn('type State is either',source)

    def test_fixed_seed(self):
        a,b=random.Random(SEED),random.Random(SEED)
        self.assertEqual([generated_tree(a,i) for i in range(30)],[generated_tree(b,i) for i in range(30)])

if __name__=='__main__':unittest.main()
