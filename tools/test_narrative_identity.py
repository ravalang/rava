"""Fingerprint metamorphic fixture contracts and grammar checks."""
import unittest
from functional_oracle import check_spec
from narrative_identity_qualification import fingerprint_cases, privacy_cases
from narrative_oracle import output


class RuleIdentityFixtureTests(unittest.TestCase):
    def test_fingerprints_have_prior_baselines(self):
        baselines=set()
        names=[]
        for case in fingerprint_cases():
            names.append(case.name)
            if case.relation=='baseline':baselines.add(case.family)
            else:self.assertIn(case.family,baselines)
            self.assertIn(case.relation,{'baseline','same','different'})
        self.assertEqual(len(names),len(set(names)))

    def test_rule_identity_sources_follow_canonical_grammar(self):
        parser=check_spec.create_parser()
        for case in fingerprint_cases():
            with self.subTest(name=case.name):check_spec.parse_source(parser,case.source)
        for name,source,secret,rule in privacy_cases():
            with self.subTest(name=name):check_spec.parse_source(parser,source)

    def test_all_fingerprint_programs_reach_a_violation(self):
        for case in fingerprint_cases():
            with self.subTest(name=case.name):self.assertRegex(output(case.source),r'^[0-9a-f]{64}\n$')

    def test_privacy_cases_retain_secret_in_the_source(self):
        for name,source,secret,rule in privacy_cases():
            with self.subTest(name=name):
                self.assertIn(secret,source)
                self.assertIn(rule,source)

    def test_changed_row_does_not_restore_shadowed_outer_name(self):
        source='def main() ret List of Int =\n  let old be 100\n  return from [1] as old\n    then transform each to old+1 as fresh\n    then transform each to old as final\n'
        from functional_oracle import OracleError
        with self.assertRaisesRegex(OracleError,'unbound name old'):output(source)


if __name__=='__main__':unittest.main()
