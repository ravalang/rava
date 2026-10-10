"""Typed DataTree source execution against independent immutable tree algorithms."""
from fractions import Fraction
import unittest
from functional_oracle import (ListValue, PairValue, VariantValue, RecordValue,
    check_spec, structural_equal, OracleLimit)
from narrative_oracle import FiniteDecimal, DictionaryValue, output
from narrative_tree_oracle import to_model, from_model, safe_location
from narrative_selector_model import TreeNode, compile_selector, locate
from narrative_tree_cases import dynamic_tree_cases


class TreeSourceOracleTests(unittest.TestCase):
    def test_all_sources_parse_and_match_expected_values(self):
        parser=check_spec.create_parser()
        for case in dynamic_tree_cases():
            with self.subTest(name=case.name):
                check_spec.parse_source(parser,case.source.decode())
                if case.output is not None:self.assertEqual(output(case.source.decode()),case.output)

    def test_node_variants_round_trip_exactly(self):
        cases=[VariantValue('DataNode','NullNode'),
               VariantValue('DataNode','BoolNode',False,True),
               VariantValue('DataNode','StringNode','Olá\n',True),
               VariantValue('DataNode','NumberNode',FiniteDecimal(Fraction(3,10)),True)]
        cases.append(VariantValue('DataNode','ListNode',ListValue(tuple(cases)),True))
        cases.append(VariantValue('DataNode','ObjectNode',DictionaryValue((PairValue('items',cases[-1]),)),True))
        for node in cases:self.assertTrue(structural_equal(from_model(to_model(node)),node))

    def test_shared_subtree_identity_is_preserved_by_conversion(self):
        node=VariantValue('DataNode','StringNode','shared',True)
        root=VariantValue('DataNode','ListNode',ListValue((node,node)),True)
        converted=to_model(root)
        self.assertIs(converted.value[0],converted.value[1])
        restored=from_model(converted)
        self.assertIs(restored.payload.storage[0],restored.payload.storage[1])

    def test_numeric_diagnostic_paths_omit_object_keys(self):
        tree=TreeNode.object(('RAVA_PRIVATE_KEY_09',TreeNode.sequence(TreeNode.scalar('private'))))
        item=locate(tree,compile_selector('* > *'))[0]
        location=safe_location(tree,item.path)
        self.assertEqual(location,'$[0][0]')
        self.assertNotIn('PRIVATE_KEY',location)
        self.assertNotIn('private',location)

    def test_deep_converters_use_explicit_worklists(self):
        node=VariantValue('DataNode','NullNode')
        for _ in range(500):node=VariantValue('DataNode','ListNode',ListValue((node,)),True)
        model=to_model(node)
        restored=from_model(model)
        self.assertTrue(structural_equal(restored,node))
        with self.assertRaises(OracleLimit):to_model(node,budget=10)
        with self.assertRaises(OracleLimit):from_model(model,budget=10)

    def test_decoder_and_schema_sources_use_their_function_arguments(self):
        names={case.name for case in dynamic_tree_cases()}
        self.assertTrue({'codec_string','codec_wrong','tree_validation_records_schema_identity','tree_validation_keeps_schema_failure'}<=names)


if __name__=='__main__':unittest.main()
