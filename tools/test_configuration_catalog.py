"""Release input records retain exact identities before host qualification."""
import hashlib
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import configuration_catalog as c


ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "fixtures/configuration"
TARGET = "aarch64-apple-darwin"


def canonical(value):
    return (json.dumps(value, ensure_ascii=True, sort_keys=True, separators=(",", ":")) + "\n").encode()


def sha(data):
    return hashlib.sha256(data).hexdigest()


class BaseReleaseTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.base = Path(self.directory.name)
        self.stage = self.base / "stage"
        (self.stage / "bin").mkdir(parents=True)
        self.payload = self.stage / "share/rava/stdlib"
        (self.payload / "identity").mkdir(parents=True)
        fixture = json.loads((FIXTURES / "catalog.json").read_bytes())
        payload_rows = []
        for name, field in [("identity/compiler-sources.json", "compiler"),
                            ("identity/core-catalog.json", "core_catalog"),
                            ("bridge.json", "private_bridge"),
                            ("catalog.json", "expected_standard_bundle_digest")]:
            data = (FIXTURES / "objects" / fixture[field]).read_bytes()
            (self.payload / name).write_bytes(data)
            payload_rows.append({"path": name, "bytes": len(data), "sha256": sha(data)})
        artifacts = {}
        for name, data, mode in [("rava", b"real staged compiler fixture", 0o755),
                                  ("librava_runtime.a", b"real staged runtime fixture", 0o644)]:
            path = self.stage / "bin" / name
            path.write_bytes(data)
            path.chmod(mode)
            artifacts[name] = {"bytes": len(data), "sha256": sha(data)}
        self.release = {
            "version": fixture["release_version"], "target": TARGET, "artifacts": artifacts,
            "standard_library": {"toolchain_version": fixture["release_version"],
                                 "language_profile": fixture["language_profile"],
                                 "bridge_digest": fixture["private_bridge"],
                                 "bundle_digest": fixture["expected_standard_bundle_digest"],
                                 "payload": sorted(payload_rows, key=lambda row: row["path"])}
        }
        self.write_release()
        self.output = self.base / "objects"

    def write_release(self):
        (self.stage / "release.json").write_bytes(canonical(self.release))

    def produce(self):
        return c.base_release(self.stage, TARGET, self.output)

    def replace_bridge(self, bridge):
        identity = self.release["standard_library"]
        bridge_data = canonical(bridge)
        (self.payload / "bridge.json").write_bytes(bridge_data)
        identity["bridge_digest"] = sha(bridge_data)
        catalog = json.loads((self.payload / "catalog.json").read_bytes())
        catalog["bridge_digest"] = sha(bridge_data)
        catalog_data = canonical(catalog)
        (self.payload / "catalog.json").write_bytes(catalog_data)
        identity["bundle_digest"] = sha(catalog_data)
        for name, data in (("bridge.json", bridge_data), ("catalog.json", catalog_data)):
            row = next(row for row in identity["payload"] if row["path"] == name)
            row.update(bytes=len(data), sha256=sha(data))
        self.write_release()
        return bridge_data

    def test_current_profiles_are_captured_without_changing_their_bytes_or_order(self):
        bridge = json.loads((self.payload / "bridge.json").read_bytes())
        bridge["profiles"] = json.loads((ROOT / "stdlib/bridge-dependencies.json").read_bytes())["profiles"]
        self.assertEqual([p["module"] for p in bridge["profiles"]], ["Rava.Pattern", "Rava.Url", "Rava.Console"])
        before = self.replace_bridge(bridge)
        result = self.produce()
        self.assertEqual(result["private_bridge"], sha(before))
        self.assertEqual((self.output / "objects" / result["private_bridge"]).read_bytes(), before)

    def test_profile_shape_and_bounds_are_checked_after_rehashing(self):
        import copy
        bridge = json.loads((self.payload / "bridge.json").read_bytes())
        profiles = json.loads((ROOT / "stdlib/bridge-dependencies.json").read_bytes())["profiles"]
        bad = [None, {}, [None], [profiles[0]] * 257]
        for key in ("module", "profile", "unicode", "engines"):
            value = copy.deepcopy(profiles); del value[0][key]; bad.append(value)
            for replacement in (None, 1, "é" * 2049):
                value = copy.deepcopy(profiles); value[0][key] = replacement; bad.append(value)
        value = copy.deepcopy(profiles); value[0]["extra"] = True; bad.append(value)
        for key in ("name", "version"):
            value = copy.deepcopy(profiles); del value[0]["engines"][0][key]; bad.append(value)
            for replacement in (None, 1, "é" * 2049):
                value = copy.deepcopy(profiles); value[0]["engines"][0][key] = replacement; bad.append(value)
        value = copy.deepcopy(profiles); value[0]["engines"][0]["extra"] = True; bad.append(value)
        value = copy.deepcopy(profiles); value[0]["engines"] = [None]; bad.append(value)
        value = copy.deepcopy(profiles); value[0]["engines"] *= 4097; bad.append(value)
        for index, value in enumerate(bad):
            with self.subTest(index=index):
                bridge["profiles"] = value
                self.replace_bridge(bridge)
                with self.assertRaises(ValueError):
                    self.produce()
                self.assertFalse(self.output.exists())

    def test_exact_preimages_and_role_specific_artifacts(self):
        result = self.produce()
        self.assertEqual((self.output / "base-release.json").read_bytes(), canonical(result))
        self.assertEqual(len(result["objects"]), 7)
        records = {}
        for row in result["objects"]:
            data = (self.output / "objects" / row["digest"]).read_bytes()
            self.assertEqual(len(data), row["length"])
            self.assertEqual(sha(data), row["digest"])
            records[row["digest"]] = json.loads(data)
        compiler = records[result["artifacts"]["compiler"]]
        reference = records[result["artifacts"]["reference"]]
        runtime = records[result["artifacts"]["runtime"]]
        self.assertEqual(compiler["files"], reference["files"])
        self.assertEqual(compiler["entry"], {"mode": "compiler", "path": "bin/rava"})
        self.assertEqual(reference["entry"], {"mode": "reference", "path": "bin/rava"})
        self.assertNotEqual(result["artifacts"]["compiler"], result["artifacts"]["reference"])
        self.assertIsNone(runtime["entry"])
        self.assertFalse(runtime["files"][0]["executable"])
        for name, key in [("identity/compiler-sources.json", "compiler"),
                           ("identity/core-catalog.json", "core_catalog")]:
            self.assertEqual((self.payload / name).read_bytes(),
                             (self.output / "objects" / result[key]).read_bytes())

    def test_create_only_delivery_and_stage_are_preserved(self):
        before = (self.stage / "bin/rava").read_bytes()
        result = self.produce()
        retained = (self.output / "base-release.json").read_bytes()
        with self.assertRaises(FileExistsError):
            self.produce()
        self.assertEqual((self.output / "base-release.json").read_bytes(), retained)
        self.assertEqual((self.stage / "bin/rava").read_bytes(), before)
        self.assertEqual(result["target"], TARGET)

    def test_tampered_base_artifact_is_rejected_before_publication(self):
        (self.stage / "bin/rava").write_bytes(b"different compiler")
        with self.assertRaisesRegex(ValueError, "base artifact differs"):
            self.produce()
        self.assertFalse(self.output.exists())

    def test_tampered_or_missing_semantic_preimage_rejects(self):
        file = self.payload / "identity/core-catalog.json"
        file.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "preimage differs"):
            self.produce()
        file.unlink()
        with self.assertRaises(FileNotFoundError):
            self.produce()
        self.assertFalse(self.output.exists())

    def test_bridge_pairing_is_checked_after_valid_object_hashes(self):
        file = self.payload / "catalog.json"
        value = json.loads(file.read_bytes())
        value["bridge_digest"] = "f" * 64
        data = canonical(value)
        file.write_bytes(data)
        identity = self.release["standard_library"]
        identity["bundle_digest"] = sha(data)
        row = next(row for row in identity["payload"] if row["path"] == "catalog.json")
        row.update(bytes=len(data), sha256=sha(data))
        self.write_release()
        with self.assertRaisesRegex(ValueError, "Standard and bridge identities differ"):
            self.produce()

    def test_symlink_file_and_directory_inputs_are_refused(self):
        file = self.stage / "bin/rava"
        replacement = self.base / "saved-rava"
        file.rename(replacement)
        file.symlink_to(replacement)
        with self.assertRaises(OSError):
            self.produce()
        file.unlink()
        replacement.rename(file)
        identity = self.payload / "identity"
        identity.rename(self.base / "saved-identity")
        identity.symlink_to(self.base / "saved-identity", target_is_directory=True)
        with self.assertRaises(OSError):
            self.produce()
        self.assertFalse(self.output.exists())

    def test_mode_target_bounds_and_duplicate_manifest_fields_reject(self):
        file = self.stage / "bin/rava"
        file.chmod(0o644)
        with self.assertRaisesRegex(ValueError, "executable mode"):
            self.produce()
        file.chmod(0o755)
        with self.assertRaisesRegex(ValueError, "target differs"):
            c.base_release(self.stage, "aarch64-unknown-linux-gnu", self.output)
        with patch.object(c, "MAX_RECORD", 10), self.assertRaisesRegex(ValueError, "bounded regular"):
            self.produce()
        (self.stage / "release.json").write_bytes(b'{"target":"x","target":"y"}')
        with self.assertRaisesRegex(ValueError, "duplicate JSON field"):
            self.produce()

    def test_snapshot_replacement_during_hashing_is_detected(self):
        original = c.os.read
        replaced = False

        def read(descriptor, count):
            nonlocal replaced
            data = original(descriptor, count)
            if data == b"real staged compiler fixture" and not replaced:
                replaced = True
                replacement = self.stage / "bin/new-rava"
                replacement.write_bytes(data)
                replacement.chmod(0o755)
                os.replace(replacement, self.stage / "bin/rava")
            return data
        with patch.object(c.os, "read", side_effect=read), self.assertRaisesRegex(ValueError, "changed"):
            self.produce()
        self.assertTrue(replaced)
        self.assertFalse(self.output.exists())

    def test_canonical_unicode_del_and_literal_escape_match_shared_encoding(self):
        self.assertEqual(c._canonical({"b": "é😀\n", "a": "\x7f\\u007f\\\x7f"}),
                         b'{"a":"\x7f\\\\u007f\\\\\x7f","b":"\\u00e9\\ud83d\\ude00\\n"}\n')
        for value in [-1, 1.5, 1 << 64, {"float": 0.1}]:
            with self.assertRaises(ValueError):
                c._canonical(value)


if __name__ == "__main__":
    unittest.main()
