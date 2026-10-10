"""Canonical grammar and independent selection checks for match fixtures."""
import random
import re
from pathlib import Path
import sys
import unittest
from matching_qualification import SEED, matching_cases, generated_case

class MatchingFixtureTests(unittest.TestCase):
    def test_named_fixtures_follow_the_canonical_grammar(self):
        sys.path.insert(0,str(Path(__file__).resolve().parent.parent/'docs/spec/v0.1/tools'))
        import check_spec
        parser=check_spec.create_parser()
        cases=matching_cases()
        self.assertEqual(len(cases),len({case.name for case in cases}))
        for case in cases:
            with self.subTest(name=case.name):
                if case.diagnostic=='E_PARSE':
                    with self.assertRaises((check_spec.gp.UnexpectedInput,check_spec.gp.DedentError,check_spec.LexicalError)):
                        check_spec.parse_source(parser,case.source.decode())
                else: check_spec.parse_source(parser,case.source.decode())

    def test_generated_selection_matches_separate_source_evaluator(self):
        rng=random.Random(SEED)
        for index in range(1024):
            case=generated_case(rng,index)
            text=case.source.decode()
            subject=int(re.search(r'return when (-?\d+)',text).group(1))
            expected=-1
            for pattern, guard, value in re.findall(r'is (-?(?:0x[0-9a-f]+|\d+)) where (true|false) then\n      yield (\d+)',text):
                parsed=int(pattern,16) if '0x' in pattern else int(pattern)
                if subject==parsed and guard=='true': expected=int(value);break
            self.assertEqual(case.output,f'{expected}\n')

    def test_generation_is_repeatable(self):
        first,second=random.Random(SEED),random.Random(SEED)
        self.assertEqual([generated_case(first,i) for i in range(32)], [generated_case(second,i) for i in range(32)])

if __name__=='__main__': unittest.main()
