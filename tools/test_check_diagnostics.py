"""Regression checks for the production catalog gate itself."""
import copy
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import check_diagnostics as catalog


class DiagnosticCatalogTests(unittest.TestCase):
    def test_out_of_line_test_helpers_are_fixtures_and_production_after_them_is_retained(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "crates/example/src"
            source.mkdir(parents=True)
            (source / "lib.rs").write_text(
                "#[cfg(test)] mod tests;\n"
                "fn production() { Reason::TypeMismatch; Diagnostic::error(\"E_TYPE\", \"failure\"); }\n"
            )
            (source / "tests.rs").write_text(
                "fn helper() { Reason::UnknownBinding; Diagnostic::error(\"E_SCOPE\", \"fixture\"); }\n"
            )
            (source / "integration_tests.rs").write_text(
                "fn fixture() { Reason::UnknownBinding; Diagnostic::error(\"E_SCOPE\", \"fixture\"); }\n"
            )
            with patch.object(catalog, "reasons", return_value={
                    "TypeMismatch": {"id": "type.mismatch"},
                    "UnknownBinding": {"id": "scope.unknown_binding"}}):
                observed = catalog.inventory(root)
            self.assertEqual(observed["producers"]["TypeMismatch"],
                             ["crates/example/src/lib.rs::production"])
            self.assertEqual(observed["producers"]["UnknownBinding"], [])
            self.assertEqual(observed["fixtures"]["UnknownBinding"],
                             ["crates/example/src/integration_tests.rs::fixture",
                              "crates/example/src/tests.rs::helper"])
            self.assertEqual([b["producer"] for b in observed["builders"]],
                             ["crates/example/src/lib.rs::production"])

    def test_rust_inventory_masks_raw_strings_comments_and_test_items_locally(self):
        text = '''// Reason::Fake
fn production() { let s = r#"Reason::Fake { }"#; Reason::TypeMismatch; }
#[cfg(test)] mod tests { #[test] fn check() { Reason::UnknownBinding; } }
fn after_test_module() { Reason::SourceRead; }
'''
        mask = catalog.rust_mask(text)
        self.assertNotIn("Fake", mask)
        regions = catalog.test_regions(text, mask)
        self.assertTrue(any(a <= mask.index("UnknownBinding") < b for a, b in regions))
        self.assertFalse(any(a <= mask.index("SourceRead") < b for a, b in regions))
        self.assertEqual([f[2] for f in catalog.functions(text, mask)],
                         ["production", "check", "after_test_module"])

    @classmethod
    def setUpClass(cls):
        cls.saved = json.loads(catalog.CATALOG.read_text())
        cls.live = catalog.inventory()

    def check_mutation(self, change):
        value = copy.deepcopy(self.saved)
        change(value)
        with patch.object(catalog, "inventory", return_value=self.live):
            with self.assertRaises(AssertionError):
                catalog.check(catalog=value)

    def test_unresolved_reason_is_rejected(self):
        self.check_mutation(lambda c: c["unresolved"].append("missing explanation"))

    def test_missing_reason_and_missing_evidence_are_rejected(self):
        self.check_mutation(lambda c: c["reasons"].pop("TypeMismatch"))
        self.check_mutation(lambda c: c["reasons"]["TypeMismatch"].update(required_evidence=[]))

    def test_new_raw_builder_cannot_silently_bypass_review(self):
        self.check_mutation(lambda c: c["builders"].pop())

    def test_deleted_fixture_is_rejected(self):
        self.check_mutation(lambda c: c["reasons"]["TypeMismatch"].update(fixtures=["absent.rs::check"]))

    def test_changed_primitive_and_situation_contracts_are_rejected(self):
        self.check_mutation(lambda c: c["primitives"][0]["signature"].update(result="Bool"))
        self.check_mutation(lambda c: c["situations"]["inventory"]["resource_shapes"].pop())


if __name__ == "__main__":
    unittest.main()
