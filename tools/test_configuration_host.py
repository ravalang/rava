"""Temporary native namespace fixtures; actual host hashing belongs to qualification."""
import os
from pathlib import Path
import tempfile
import unittest
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.inventory import Root


class NativeNamespaceTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)
        (self.root / "lib").mkdir()
        (self.root / "lib/libA.1.tbd").write_bytes(b"library A\n")
        (self.root / "lib/libAB.tbd").write_bytes(b"different library\n")
        (self.root / "lib/libA.tbd").symlink_to("libA.1.tbd")
        (self.root / "alias").symlink_to("lib", target_is_directory=True)

    def tearDown(self):
        self.temporary.cleanup()

    def test_regular_content_semantic_mode_and_flattened_aliases(self):
        with Root(self.root) as root:
            row = root.capture_file("alias/libA.tbd")
            self.assertEqual(row["path"], "lib/libA.1.tbd")
            self.assertFalse(row["executable"])
            self.assertEqual(root.aliases["alias"], {"path":"alias", "target":"lib", "kind":"directory"})
            self.assertEqual(root.aliases["lib/libA.tbd"]["target"], "lib/libA.1.tbd")
            root.verify()
            self.assertEqual(len(root.files), 1)
            self.assertEqual(root.record("aarch64-apple-darwin", "library")["target"], "aarch64-apple-darwin")

    def test_alias_target_resolves_intermediate_link_before_parent(self):
        (self.root / "actual/deep").mkdir(parents=True)
        (self.root / "actual/value").write_bytes(b"selected physical value")
        (self.root / "value").write_bytes(b"lexically collapsed value")
        (self.root / "hop").symlink_to("actual/deep", target_is_directory=True)
        (self.root / "outer").symlink_to("hop/../value")
        (self.root / "search").symlink_to("hop/..", target_is_directory=True)
        with Root(self.root) as root:
            row = root.capture_file("outer")
            self.assertEqual(row["path"], "actual/value")
            self.assertEqual(row["length"], len(b"selected physical value"))
            self.assertEqual(root.aliases["hop"]["target"], "actual/deep")
            self.assertEqual(root.aliases["outer"]["target"], "actual/value")
            search = root.capture_search("search", {"file": "value"})
            self.assertEqual(search["directory"], "actual")
            self.assertEqual(search["candidates"], ["actual/value"])
            self.assertNotIn("value", root.files)
            root.verify()

    def test_library_namespace_distinguishes_similar_names_and_detects_additions(self):
        with Root(self.root) as root:
            row = root.capture_search("lib", {"library":"A"})
            self.assertEqual(row["candidates"], ["lib/libA.1.tbd", "lib/libA.tbd"])
            retained = root.budget.retained
            root.verify(False)
            root.verify(False)
            self.assertEqual(root.budget.retained, retained)
            (self.root / "lib/libA.a").write_bytes(b"new candidate")
            with self.assertRaisesRegex(CaptureError, "namespace changed"):
                root.verify(False)

    def test_empty_namespace_survives_as_a_record_and_detects_new_candidate(self):
        with Root(self.root) as root:
            row = root.capture_search("lib", {"library":"Absent"})
            self.assertEqual(row["candidates"], [])
            self.assertEqual(root.record("aarch64-apple-darwin", "library")["searches"], [row])
            (self.root / "lib/libAbsent.dylib").write_bytes(b"new")
            with self.assertRaises(CaptureError):
                root.verify(False)

    def test_directory_alias_search_uses_canonical_candidates(self):
        with Root(self.root) as root:
            row = root.capture_search("alias", {"library":"A"})
            self.assertEqual(row["directory"], "lib")
            self.assertEqual(row["candidates"], ["lib/libA.1.tbd", "lib/libA.tbd"])
            self.assertEqual(root.record("aarch64-apple-darwin", "library")["searches"], [row])
            root.verify()
        with Root(self.root) as root:
            root.capture_search("alias", {"library":"Missing"})
            with self.assertRaisesRegex(CaptureError, "captured closure"):
                root.record("aarch64-apple-darwin", "library")

    def test_empty_search_pins_directory_identity(self):
        with Root(self.root) as root:
            root.capture_search("lib", {"library":"Missing"})
            (self.root / "lib").rename(self.root / "old-lib")
            (self.root / "lib").mkdir()
            with self.assertRaisesRegex(CaptureError, "directory changed"):
                root.verify(False)

    def test_nested_missing_search_retains_every_absent_component(self):
        with Root(self.root) as root:
            row = root.capture_search("missing/inner", {"library":"A"})
            self.assertEqual(row["candidates"], [])
            self.assertEqual(root._absent_directories["missing/inner"], ("", ("missing", "inner")))
            root.verify(False)
            (self.root / "missing").mkdir()
            with self.assertRaisesRegex(CaptureError, "component appeared"):
                root.verify(False)

    def test_absent_search_pins_existing_parent_and_rejects_alias_appearance(self):
        with Root(self.root) as root:
            root.capture_search("lib/missing/inner", {"library":"A"})
            (self.root / "lib").rename(self.root / "old-lib")
            (self.root / "lib").mkdir()
            with self.assertRaisesRegex(CaptureError, "parent was replaced"):
                root.verify(False)
        with Root(self.root) as root:
            root.capture_search("not-here", {"library":"A"})
            (self.root / "not-here").symlink_to("lib", target_is_directory=True)
            with self.assertRaises(CaptureError):
                root.verify(False)

    def test_missing_parent_handle_bound_and_metadata_transfer(self):
        with Root(self.root) as root:
            root.capture_search("missing/inner", {"library":"A"})
            peak = root.budget.peak
        with Root(self.root, Budget(Limits(metadata=peak))) as root:
            root.capture_search("missing/inner", {"library":"A"})
        with Root(self.root, Budget(Limits(metadata=peak-1))) as root:
            with self.assertRaisesRegex(CaptureError, "metadata"):
                root.capture_search("missing/inner", {"library":"A"})
        with Root(self.root) as root:
            for index in range(128):
                (self.root / str(index)).mkdir()
                root.capture_search(f"{index}/missing", {"library":"A"})
            (self.root / "extra").mkdir()
            with self.assertRaisesRegex(CaptureError, "parent count"):
                root.capture_search("extra/missing", {"library":"A"})

    def test_alias_retarget_replacement_and_escape_are_rejected(self):
        with Root(self.root) as root:
            root.capture_file("lib/libA.tbd")
            (self.root / "lib/libA.tbd").unlink()
            (self.root / "lib/libA.tbd").symlink_to("libAB.tbd")
            with self.assertRaises(CaptureError):
                root.verify(False)
        (self.root / "escape").symlink_to("../outside")
        with Root(self.root) as root, self.assertRaisesRegex(CaptureError, "escapes"):
            root.resolve("escape")

    def test_alias_cycle_and_invalid_namespace_entry_reject(self):
        (self.root / "one").symlink_to("two")
        (self.root / "two").symlink_to("one")
        with Root(self.root) as root, self.assertRaisesRegex(CaptureError, "cycle"):
            root.resolve("one")
        (self.root / "lib/libA.directory").mkdir()
        with Root(self.root) as root, self.assertRaisesRegex(CaptureError, "file"):
            root.capture_search("lib", {"library":"A"})

    def test_same_bytes_replacement_during_hash_is_detected(self):
        target = self.root / "lib/libA.1.tbd"
        def replace():
            staged = self.root / "replacement"
            staged.write_bytes(target.read_bytes())
            os.replace(staged, target)
        with Root(self.root) as root, self.assertRaisesRegex(CaptureError, "changed"):
            root.capture_file("lib/libA.1.tbd", replace)

    def test_file_work_and_record_limits_are_admitted_before_storage(self):
        with Root(self.root, Budget(Limits(hash_work=1))) as root:
            with self.assertRaisesRegex(CaptureError, "hash-work"):
                root.capture_file("lib/libA.1.tbd")
            self.assertEqual(root.files, {})
        with Root(self.root, Budget(Limits(records=1))) as root:
            root.capture_file("lib/libA.1.tbd")
            with self.assertRaisesRegex(CaptureError, "record"):
                root.capture_file("lib/libAB.tbd")

    def test_metadata_peak_boundary_and_literal_root_pinning(self):
        with Root(self.root) as root:
            root.capture_file("lib/libA.tbd")
            peak = root.budget.peak
        with Root(self.root, Budget(Limits(metadata=peak))) as root:
            root.capture_file("lib/libA.tbd")
        with Root(self.root, Budget(Limits(metadata=peak-1))) as root:
            with self.assertRaisesRegex(CaptureError, "metadata"):
                root.capture_file("lib/libA.tbd")
        selected = self.root / "selected"
        selected.symlink_to("lib", target_is_directory=True)
        with Root(selected) as root:
            root.capture_file("libA.1.tbd")
            selected.unlink()
            selected.mkdir()
            with self.assertRaisesRegex(CaptureError, "root changed"):
                root.verify(False)


if __name__ == "__main__":
    unittest.main()
