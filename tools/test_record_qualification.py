"""Validate canonical record fixtures and independent generated field values."""
from pathlib import Path
import random
import re
import sys
import unittest
from record_qualification import SEED,record_cases,generated_record

class RecordFixtures(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0,str(Path(__file__).resolve().parent.parent/'docs/spec/v0.1/tools'))
        import check_spec
        cls.reference=check_spec;cls.parser=check_spec.create_parser()
    def test_names_and_outcomes_are_unique(self):
        cases=record_cases();self.assertEqual(len(cases),len({c.name for c in cases}))
        for case in cases:self.assertNotEqual(case.output is None,case.diagnostic is None)
    def test_canonical_record_cases(self):
        errors=(self.reference.gp.UnexpectedInput,self.reference.gp.DedentError,self.reference.LexicalError)
        for case in record_cases():
            with self.subTest(name=case.name):
                if case.name in ['record_malformed_projection']:
                    with self.assertRaises(errors):self.reference.parse_source(self.parser,case.source.decode())
                else:self.reference.parse_source(self.parser,case.source.decode())
    def test_generated_source_reconstructs_expected_values(self):
        rng=random.Random(SEED)
        for i in range(1024):
            generated=generated_record(rng,i);text=generated.case.source.decode()
            fields={name:int(value) for name,value in re.findall(r'(field\d+): (-?\d+)',text)}
            bias=int(re.search(r'bias: (-?\d+)',text).group(1))
            result=bias
            for name,weight in re.findall(r'envelope\.content\.(field\d+) \* \((-?\d+)\)',text):result+=fields[name]*int(weight)
            self.assertEqual(f'{result}\n',generated.case.output)
            self.assertEqual(result,generated.expected())
            if i<128:self.reference.parse_source(self.parser,text)
    def test_generated_cases_are_repeatable(self):
        a,b=random.Random(SEED),random.Random(SEED)
        self.assertEqual([generated_record(a,i) for i in range(100)],[generated_record(b,i) for i in range(100)])

if __name__=='__main__':unittest.main()
