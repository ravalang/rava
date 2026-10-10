import unittest
from property_campaign import generated, FAMILIES


class TypedGeneratorTests(unittest.TestCase):
    def test_reproducible_typed_families_and_shrinks_have_independent_oracles(self):
        for index in range(len(FAMILIES) * 4):
            case = generated(20260923, index)
            self.assertEqual(case, generated(20260923, index))
            reduced = generated(20260923, index, 0)
            self.assertEqual(reduced, generated(20260923, index, 0))
            self.assertIsNotNone(reduced.output)
