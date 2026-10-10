"""The routine suite retains its selected semantics and published bindings."""
import json
from pathlib import Path
import unittest
from m05_acceptance import corpus, verify_contract
from m05_smoke import CASES

class RuntimeSmokeTests(unittest.TestCase):
    def test_every_selected_case_exists_once(self):
        source,resources=corpus(0)
        names=[case.name for case in source]+[resource.case.name for resource in resources]
        self.assertEqual(len(CASES),18)
        self.assertEqual(len(CASES),len(set(CASES)))
        for name in CASES:self.assertEqual(names.count(name),1,name)

    def test_contract_and_diagnostic_bindings_are_present(self):
        fixtures=Path(__file__).resolve().parent/'fixtures/m05'
        self.assertEqual(verify_contract(json.loads((fixtures/'contract.json').read_text())),[])
        diagnostics=json.loads((fixtures/'diagnostics.json').read_text())
        self.assertEqual(diagnostics['resource'],'E_RESOURCE')
        self.assertEqual(diagnostics['effect'],'E_EFFECT')
        self.assertEqual(diagnostics['grant_absent'],{'code':'E_GRANT','status':1})
if __name__=='__main__':unittest.main()
