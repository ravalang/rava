"""Shape and grammar checks for the independent origin-review cases."""
import json
import unittest
from functional_oracle import check_spec
from module_origin_qualification import cases, manifest

class OriginCaseTests(unittest.TestCase):
    def test_names_and_expectations_are_unique(self):
        rows=list(cases())
        self.assertEqual(len(rows),12)
        self.assertEqual(len({c.name for c in rows}),len(rows))
        for case in rows:
            self.assertNotEqual(case.output is None,case.diagnostic is None,case.name)

    def test_case_sources_follow_canonical_grammar(self):
        parser=check_spec.create_parser()
        for case in cases():
            for domain,text in case.sources.items():
                with self.subTest(case=case.name,domain=domain):
                    check_spec.parse_source(parser,text)

    def test_manifest_maps_all_sources_explicitly(self):
        for case in cases():
            text=manifest(case.sources)
            self.assertIn('[grants]\n',text)
            for domain in case.sources:
                self.assertIn(json.dumps(domain)+'='+json.dumps(domain+'.rava'),text)

    def test_diagnostics_include_each_original_line_ending(self):
        rows={case.name:case for case in cases()}
        for name,ending in [('lf','\n'),('crlf','\r\n'),('cr','\r')]:
            text=rows['imported_diagnostic_'+name].sources['Models']
            self.assertIn('café 😀',text)
            self.assertEqual(text.count(ending),4)

if __name__=='__main__':unittest.main()
