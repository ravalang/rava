"""Grammar and independent bounded-loop oracle checks."""
import random
import re
import sys
from pathlib import Path
import unittest
from repeat_qualification import SEED,repeat_cases,generated_repeat
class RepeatFixtureTests(unittest.TestCase):
    def test_fixtures_match_canonical_grammar(self):
        sys.path.insert(0,str(Path(__file__).resolve().parent.parent/'docs/spec/v0.1/tools'))
        import check_spec
        parser=check_spec.create_parser();cases=repeat_cases()
        self.assertEqual(len(cases),len({c.name for c in cases}))
        for case in cases:
            with self.subTest(name=case.name):
                if case.diagnostic=='E_PARSE':
                    with self.assertRaises((check_spec.gp.UnexpectedInput,check_spec.gp.DedentError,check_spec.LexicalError)):check_spec.parse_source(parser,case.source.decode())
                else:check_spec.parse_source(parser,case.source.decode())
    def test_generated_loop_matches_closed_form(self):
        rng=random.Random(SEED)
        for i in range(1024):
            case=generated_repeat(rng,i);text=case.source.decode()
            start=int(re.search(r'state be (-?\d+)',text).group(1));bound=int(re.search(r'state >= (-?\d+)',text).group(1));step=int(re.search(r'state \+ (\d+)',text).group(1))
            count=max(0,(bound-start+step-1)//step)
            self.assertEqual(case.output,f'{start+count*step}\n')
    def test_seed_is_reproducible(self):
        a,b=random.Random(SEED),random.Random(SEED)
        self.assertEqual([generated_repeat(a,i) for i in range(50)],[generated_repeat(b,i) for i in range(50)])
if __name__=='__main__':unittest.main()
