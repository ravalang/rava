"""Keep runnable narrative examples aligned with their acceptance cases."""
from pathlib import Path
import json
import unittest
from narrative_cases import all_cases
from narrative_boundaries import data_runtime_cases
from narrative_oracle import output
from functional_oracle import check_spec

ROOT=Path(__file__).resolve().parent.parent

class NarrativeExampleTests(unittest.TestCase):
    def test_runnable_examples_match_source_acceptance(self):
        cases={case.name:case for case in all_cases()}
        manifest=json.loads((ROOT/'examples/native/narrative-examples.json').read_text())
        self.assertEqual(len(manifest),11)
        self.assertEqual(len({item['path'] for item in manifest}),11)
        parser=check_spec.create_parser()
        for item in manifest:
            source=(ROOT/item['path']).read_bytes()
            with self.subTest(path=item['path']):
                self.assertEqual(check_spec.parse_source(parser,source.decode()),
                                 check_spec.parse_source(parser,cases[item['case']].source.decode()))
                self.assertEqual(item['output'],cases[item['case']].output)
                self.assertEqual(output(source.decode()),item['output'])

    def test_dynamic_storage_cases_are_finite_canonical_programs(self):
        parser=check_spec.create_parser()
        for case in data_runtime_cases():
            with self.subTest(name=case.name):
                check_spec.parse_source(parser,case.source)
                self.assertEqual(case.code,0)
                self.assertEqual(output(case.source,steps=500000),case.output)
                self.assertIn('RAVA_MAX_HEAP_BYTES',case.environment)

if __name__=='__main__':unittest.main()
