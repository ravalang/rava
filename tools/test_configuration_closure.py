"""SDK closure tests over retained normalized inputs and pinned namespaces."""
from pathlib import Path
import tempfile
import unittest
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.closure import sdk_closure
from configuration_host.inventory import Root


def stub(name, requires=(), target="arm64e-macos"):
    text = f"--- !tapi-tbd\ntbd-version: 4\ntargets: [ {target} ]\ninstall-name: '{name}'\n"
    if requires:
        text += f"reexported-libraries:\n  - targets: [ {target} ]\n    libraries: [ "
        text += ", ".join(f"'{name}'" for name in requires) + " ]\n"
    return text.encode()


class SdkClosureTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.path = Path(self.temporary.name)
        self.inputs = {}

    def tearDown(self):
        self.temporary.cleanup()

    def put(self, path, raw):
        destination = self.path / path
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_bytes(raw)
        self.inputs[path] = raw

    def run_closure(self, seeds=("usr/lib/libRoot.tbd",), limits=None, targets=("arm64e-macos",)):
        with Root(self.path, Budget(limits)) as root:
            result = sdk_closure(root, targets, seeds, self.inputs.__getitem__)
            root.verify(False)
            return result, root.record("aarch64-apple-darwin", "sdk"), root.budget

    def test_actual_sdk_fixture_composes_with_its_external_dependency(self):
        raw = (Path(__file__).parent / "fixtures/configuration-host/macos-libiconv.tbd").read_bytes()
        self.put("usr/lib/libiconv.2.tbd", raw)
        self.put("usr/lib/libcharset.1.tbd", stub("/usr/lib/libcharset.1.dylib"))
        closure, record, _ = self.run_closure(("usr/lib/libiconv.2.tbd",))
        self.assertEqual(closure.depth, 2)
        self.assertEqual(len(closure.files), 2)
        requirement = closure.requirements[0]
        self.assertEqual((requirement.target, requirement.install_name),
                         ("arm64e-macos", "/usr/lib/libcharset.1.dylib"))
        self.assertEqual(requirement.candidates, requirement.providers)
        self.assertEqual([(r["query"], r["candidates"]) for r in record["searches"]], [
            ({"file": "libcharset.1.dylib"}, []),
            ({"file": "libcharset.1.tbd"}, ["usr/lib/libcharset.1.tbd"]),
        ])

    def test_embedded_documents_and_shared_candidates_are_described_once(self):
        root = stub("/usr/lib/libRoot.dylib", ("/usr/lib/libEmbedded.dylib", "/usr/lib/libChild.dylib"))
        root += stub("/usr/lib/libEmbedded.dylib")
        self.put("usr/lib/libRoot.tbd", root)
        self.put("usr/lib/libChild.tbd", stub("/usr/lib/libChild.dylib"))
        (self.path / "usr/lib/libChild.dylib").symlink_to("libChild.tbd")
        calls = []
        def normalize(name):
            calls.append(name)
            return self.inputs[name]
        with Root(self.path) as root:
            closure = sdk_closure(root, ("arm64e-macos",),
                                  ("usr/lib/libRoot.tbd", "usr/lib/libChild.tbd"), normalize)
            self.assertEqual(calls, ["usr/lib/libRoot.tbd", "usr/lib/libChild.tbd"])
            self.assertEqual(len(closure.requirements), 2)
            child, embedded = closure.requirements
            self.assertEqual(child.candidates, (1,))
            self.assertEqual(embedded.candidates, ())
            self.assertEqual(embedded.providers, (0,))
            self.assertEqual(len(root.searches), 4)
            root.verify()
            (self.path / "usr/lib/libEmbedded.tbd").write_bytes(stub("/usr/lib/libEmbedded.dylib"))
            with self.assertRaisesRegex(CaptureError, "namespace changed"):
                root.verify(False)

    def test_embedded_physical_companion_is_captured_with_recursive_dependencies(self):
        embedded = "/usr/lib/libEmbedded.dylib"
        source = stub("/usr/lib/libRoot.dylib", (embedded,)) + stub(embedded)
        self.put("usr/lib/libRoot.tbd", source)
        self.put("usr/lib/libEmbedded.tbd", stub(embedded, ("/usr/lib/libLeaf.dylib",)))
        self.put("usr/lib/libLeaf.tbd", stub("/usr/lib/libLeaf.dylib"))
        closure, record, _ = self.run_closure()
        self.assertEqual([row.path for row in closure.files],
                         ["usr/lib/libRoot.tbd", "usr/lib/libEmbedded.tbd", "usr/lib/libLeaf.tbd"])
        self.assertEqual(closure.requirements[0].providers, (1,))
        self.assertEqual(closure.depth, 3)
        self.assertEqual(len(record["searches"]), 4)

    def test_present_companion_requires_its_exact_target_and_install_name(self):
        embedded = "/usr/lib/libEmbedded.dylib"
        self.put("usr/lib/libRoot.tbd", stub("/usr/lib/libRoot.dylib", (embedded,), "arm64-macos")
                 + stub(embedded, target="arm64-macos"))
        for raw in (stub(embedded, target="arm64e-macos"),
                    stub("/usr/lib/libOther.dylib", target="arm64-macos")):
            self.put("usr/lib/libEmbedded.tbd", raw)
            with self.assertRaisesRegex(CaptureError, "target and install name"):
                self.run_closure(targets=("arm64-macos", "arm64e-macos"))

    def test_framework_current_alias_records_the_actual_candidate_binding(self):
        name = "/System/Library/Frameworks/Widget.framework/Versions/Current/Widget"
        self.put("usr/lib/libRoot.tbd", stub("/usr/lib/libRoot.dylib", (name,)))
        canonical = "System/Library/Frameworks/Widget.framework/Versions/A/Widget.tbd"
        self.put(canonical, stub(name))
        (self.path / "System/Library/Frameworks/Widget.framework/Versions/Current").symlink_to("A")
        closure, record, _ = self.run_closure()
        self.assertEqual(closure.files[1].path, canonical)
        self.assertEqual(record["aliases"], [{
            "path": "System/Library/Frameworks/Widget.framework/Versions/Current",
            "target": "System/Library/Frameworks/Widget.framework/Versions/A", "kind": "directory"}])

    def test_candidate_name_and_architecture_substitution_fail(self):
        self.put("usr/lib/libRoot.tbd", stub("/usr/lib/libRoot.dylib", ("/usr/lib/libChild.dylib",), "arm64-macos"))
        for raw in (stub("/usr/lib/libOther.dylib", target="arm64-macos"),
                    stub("/usr/lib/libChild.dylib", target="arm64e-macos")):
            self.put("usr/lib/libChild.tbd", raw)
            with self.assertRaisesRegex(CaptureError, "target and install name"):
                self.run_closure(targets=("arm64-macos", "arm64e-macos"))

    def test_missing_required_candidates_are_both_sealed(self):
        self.put("usr/lib/libRoot.tbd", stub("/usr/lib/libRoot.dylib", ("/missing/inner/libGone.dylib",)))
        with Root(self.path) as root:
            with self.assertRaisesRegex(CaptureError, "no candidate"):
                sdk_closure(root, ("arm64e-macos",), ("usr/lib/libRoot.tbd",), self.inputs.__getitem__)
            self.assertEqual(len(root.searches), 2)
            self.assertTrue(all(row["candidates"] == [] for row in root.searches.values()))
            (self.path / "missing").mkdir()
            with self.assertRaisesRegex(CaptureError, "component appeared"):
                root.verify(False)

    def graph(self, count, cycle=False, tail=0):
        for index in range(count + tail):
            following = (index + 1) % count if cycle and index < count else index + 1
            required = [f"/lib{following}.dylib"] if following < count + tail else []
            if cycle and index == count - 1 and tail:
                required.append(f"/lib{count}.dylib")
            self.put(f"lib{index}.tbd", stub(f"/lib{index}.dylib", required))

    def test_chain_exact_depth_and_one_beyond(self):
        self.graph(64)
        self.assertEqual(self.run_closure(("lib0.tbd",))[0].depth, 64)
        self.put("lib63.tbd", stub("/lib63.dylib", ("/lib64.dylib",)))
        self.put("lib64.tbd", stub("/lib64.dylib"))
        with self.assertRaisesRegex(CaptureError, "depth exceeds"):
            self.run_closure(("lib0.tbd",))

    def test_cycle_component_weight_and_successor_are_counted(self):
        self.graph(63, cycle=True, tail=1)
        self.assertEqual(self.run_closure(("lib0.tbd",))[0].depth, 64)
        self.put("lib63.tbd", stub("/lib63.dylib", ("/lib64.dylib",)))
        self.put("lib64.tbd", stub("/lib64.dylib"))
        with self.assertRaisesRegex(CaptureError, "depth exceeds"):
            self.run_closure(("lib0.tbd",))

    def test_cycle_alone_cannot_hide_more_than_64_files(self):
        self.graph(64, cycle=True)
        self.assertEqual(self.run_closure(("lib0.tbd",))[0].depth, 64)
        self.graph(65, cycle=True)
        with self.assertRaisesRegex(CaptureError, "depth exceeds"):
            self.run_closure(("lib0.tbd",))

    def test_diamond_depth_uses_longest_path_and_all_candidate_edges(self):
        self.put("usr/lib/libRoot.tbd", stub("/usr/lib/libRoot.dylib", ("/libA.dylib", "/libB.dylib")))
        self.put("libA.tbd", stub("/libA.dylib", ("/libB.dylib",)))
        self.put("libB.tbd", stub("/libB.dylib"))
        # Both present candidates are described even when only one supplies B.
        self.put("libB.dylib", stub("/libAlternate.dylib"))
        closure, _, _ = self.run_closure()
        self.assertEqual(closure.depth, 3)
        self.assertEqual(len(closure.files), 4)
        self.assertTrue(any(len(row.candidates) == 2 and len(row.providers) == 1 for row in closure.requirements))

    def test_normalizer_cannot_replace_the_captured_candidate(self):
        self.put("usr/lib/libRoot.tbd", stub("/usr/lib/libRoot.dylib"))
        def normalize(name):
            original = self.path / name
            replacement = self.path / "replacement"
            replacement.write_bytes(self.inputs[name])
            replacement.replace(original)
            return self.inputs[name]
        with Root(self.path) as root, self.assertRaisesRegex(CaptureError, "revision changed"):
            sdk_closure(root, ("arm64e-macos",), ("usr/lib/libRoot.tbd",), normalize)

    def test_combined_metadata_exact_peak_and_record_limit(self):
        self.put("usr/lib/libRoot.tbd", stub("/usr/lib/libRoot.dylib", ("/libChild.dylib",)))
        self.put("libChild.tbd", stub("/libChild.dylib"))
        _, _, budget = self.run_closure()
        self.run_closure(limits=Limits(metadata=budget.peak))
        with self.assertRaisesRegex(CaptureError, "metadata"):
            self.run_closure(limits=Limits(metadata=budget.peak - 1))
        with self.assertRaisesRegex(CaptureError, "record"):
            self.run_closure(limits=Limits(records=3))


if __name__ == "__main__":
    unittest.main()
