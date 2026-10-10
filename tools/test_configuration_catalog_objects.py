"""Catalog encoding owns bounded bytes and a complete typed object closure."""
import copy
import hashlib
import unittest
import weakref
from unittest.mock import patch

from configuration_catalog import _canonical
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.catalog_objects import Objects, encode, measure


class CatalogObjectTests(unittest.TestCase):
    def test_mutable_encoder_buffer_drops_before_its_allowance_is_released(self):
        value = {"retained": ["value"]}
        length, scratch = measure(value, 1 << 20)
        live = []
        class Tracked(bytearray):
            pass
        def allocate(amount):
            result = Tracked(amount)
            live.append(weakref.ref(result))
            return result
        class WatchingBudget(Budget):
            def release(self, amount):
                if amount == length + scratch:
                    self.assert_dropped = all(reference() is None for reference in live)
                super().release(amount)
        budget = WatchingBudget()
        with patch('configuration_host.catalog_objects.bytearray',allocate,create=True):
            encode(value,budget)
        self.assertTrue(budget.assert_dropped)

    def test_encoding_matches_shared_canonical_vectors(self):
        values = [None, True, False, 0, (1 << 64) - 1, [], {},
                  {"z": ["é😀", "\x7f", "\\u007f", "\\\x7f", "\x00\b\f\n\r\t"],
                   "a": {"path": "System/Library/example", "empty": ""}}]
        for value in values:
            with self.subTest(value=value):
                budget = Budget()
                before = copy.deepcopy(value)
                encoded = encode(value, budget)
                self.assertEqual(encoded.data, _canonical(value))
                self.assertEqual(budget.retained, encoded.charge)
                self.assertEqual(value, before)

    def test_exact_and_one_byte_short_overlap_before_destination_allocation(self):
        value = {"source": ["é😀", "a" * 4096], "version": 1}
        length, scratch = measure(value, 1 << 20)
        required = 64 + 2 * length + scratch
        budget = Budget(Limits(metadata=required))
        encoded = encode(value, budget)
        self.assertEqual(budget.peak, required)
        self.assertEqual(encoded.data, _canonical(value))
        short = Budget(Limits(metadata=required - 1))
        with patch("builtins.bytearray", side_effect=AssertionError("allocated")):
            with self.assertRaisesRegex(CaptureError, "metadata limit"):
                encode(value, short)
        self.assertEqual(short.retained, 0)

    def test_malformed_values_fail_before_encoding(self):
        for value in [-1, 1 << 64, 1.5, (1,), b"bytes", {3: "key"},
                      "\ud800", "é" * 2049]:
            with self.subTest(value=type(value)):
                budget = Budget()
                with self.assertRaises(CaptureError):
                    encode(value, budget)
                self.assertEqual(budget.retained, 0)
        nested = []
        for _ in range(65):
            nested = [nested]
        with self.assertRaisesRegex(CaptureError, "structure"):
            encode(nested, Budget())

    def test_equal_objects_share_bytes_and_typed_references(self):
        budget = Budget()
        objects = Objects(budget)
        child = objects.add("semantic-sources", {"sources": [], "schema": 1})
        value = {"compiler": child}
        parent = objects.add("artifact", value, (("semantic-sources", child),))
        retained = budget.retained
        self.assertEqual(objects.add("artifact", value, (("semantic-sources", child),)), parent)
        self.assertEqual(budget.retained, retained)
        self.assertEqual(parent, hashlib.sha256(_canonical(value)).hexdigest())
        objects.closure((("artifact", parent),))
        with self.assertRaisesRegex(CaptureError, "conflicting"):
            objects.add("native-tool", value, (("semantic-sources", child),))
        self.assertEqual(budget.retained, retained)
        with self.assertRaisesRegex(CaptureError, "conflicting"):
            objects.add("artifact", value)
        self.assertEqual(budget.retained, retained)

    def test_missing_wrong_role_unreachable_and_cycle_references_reject(self):
        objects = Objects(Budget())
        first = objects.add("tool-data", {"files": []})
        with self.assertRaisesRegex(CaptureError, "different role"):
            objects.closure((("artifact", first),))
        with self.assertRaisesRegex(CaptureError, "absent"):
            objects.closure((("tool-data", "0" * 64),))
        objects.evidence(b"unused evidence\n")
        with self.assertRaisesRegex(CaptureError, "unreachable"):
            objects.closure((("tool-data", first),))
        # Exercise the generic graph checker independently of the hash preimage
        # relation; the typed record adapter supplies all production edges.
        from configuration_host.catalog_objects import Object
        objects.values[first] = Object("tool-data", b"{}\n", (("tool-data", first),))
        with self.assertRaisesRegex(CaptureError, "cycle"):
            objects.closure((("tool-data", first),))

    def test_evidence_has_total_bound_and_index_is_sorted(self):
        objects = Objects(Budget(Limits(evidence=8)))
        one = objects.evidence(b"one\n")
        two = objects.evidence(b"two\n")
        self.assertEqual(objects.evidence(b"one\n"), one)
        with self.assertRaisesRegex(CaptureError, "evidence total"):
            objects.evidence(b"3")
        objects.closure((("evidence", one), ("evidence", two)))
        self.assertEqual([row["digest"] for row in objects.index()], sorted((one, two)))


if __name__ == "__main__":
    unittest.main()
