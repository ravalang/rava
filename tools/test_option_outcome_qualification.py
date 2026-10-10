"""Canonical grammar checks for the built-in outcome source cases."""
from pathlib import Path
import sys
import unittest
from option_outcome_qualification import builtin_cases

class BuiltinFixtures(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0,str(Path(__file__).resolve().parent.parent/'docs/spec/v0.1/tools'))
        import check_spec
        cls.reference=check_spec;cls.parser=check_spec.create_parser()
    def test_unique_outcomes(self):
        cases=builtin_cases();self.assertEqual(len(cases),len({c.name for c in cases}))
        for c in cases:self.assertNotEqual(c.output is None,c.diagnostic is None,c.name)
    def test_canonical_source(self):
        errors=(self.reference.gp.UnexpectedInput,self.reference.gp.DedentError,self.reference.LexicalError)
        for c in builtin_cases():
            with self.subTest(name=c.name):
                if c.diagnostic=='E_PARSE':
                    with self.assertRaises(errors):self.reference.parse_source(self.parser,c.source.decode())
                else:self.reference.parse_source(self.parser,c.source.decode())
    def test_required_contracts_have_cases(self):
        names={c.name for c in builtin_cases()}
        for name in ['option_later_local_constraint','outcome_imperfect_is_data','outcome_unused_binding','propagate_skips_subsequent_call','outcome_reason_identity_mismatch']:
            self.assertIn(name,names)
if __name__=='__main__':unittest.main()
