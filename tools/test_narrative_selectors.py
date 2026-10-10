"""Selector parsing, immutable traversal and cardinality reference tests."""
from fractions import Fraction
import unittest
from narrative_selector_model import (TreeNode as N, Selector, SelectorStep,
    SelectorError, compile_selector, locate, select_one, replace_one)


class SelectorModelTests(unittest.TestCase):
    def fixture(self):
        return N.object(('users',N.sequence(
            N.object(('name',N.scalar('Lina')),('active',N.scalar(True))),
            N.object(('name',N.scalar('Ada')),('active',N.scalar(False))))),
            ('metadata',N.object(('count',N.scalar(2)))))

    def test_named_child_and_index(self):
        selected=select_one(self.fixture(),compile_selector('users[1] > name'))
        self.assertEqual(selected.kind,'present')
        self.assertEqual(selected.node,N.scalar('Ada'))
        self.assertEqual(selected.matches[0].path,('users',1,'name'))

    def test_wildcard_list_preserves_order(self):
        matches=locate(self.fixture(),compile_selector('users > * > name'))
        self.assertEqual([m.node.value for m in matches],['Lina','Ada'])

    def test_object_wildcard_uses_unicode_scalar_order(self):
        root=N.object(('é',N.scalar(1)),('z',N.scalar(2)),('a',N.scalar(3)))
        self.assertEqual([m.path for m in locate(root,compile_selector('*'))],[('a',),('z',),('é',)])

    def test_steps_are_direct_child_edges(self):
        root=N.object(('outer',N.object(('name',N.scalar('nested')))))
        self.assertEqual(locate(root,compile_selector('name')),())
        self.assertEqual(select_one(root,compile_selector('outer > name')).node,N.scalar('nested'))

    def test_no_match_is_an_ordinary_absence(self):
        for source in ['missing','users[999]','users > name','users[1] > missing','metadata > count > *']:
            with self.subTest(source=source):self.assertEqual(select_one(self.fixture(),compile_selector(source)).kind,'absent')

    def test_ambiguity_preserves_each_location(self):
        selected=select_one(self.fixture(),compile_selector('users > *'))
        self.assertEqual(selected.kind,'ambiguous')
        self.assertEqual([m.path for m in selected.matches],[('users',0),('users',1)])

    def test_named_steps_case_sensitive(self):
        self.assertEqual(select_one(self.fixture(),compile_selector('Users')).kind,'absent')

    def test_invalid_selectors_have_offsets(self):
        for source,offset in [('',0),('1name',0),('users[-1]',6),('users[]',6),('users[1',7),
                ('users > ',8),('users.name',5),('users **',5),('*[0]',1),('á',0)]:
            with self.subTest(source=source):
                with self.assertRaises(SelectorError) as error:compile_selector(source)
                self.assertEqual(error.exception.offset,offset)

    def test_leading_zero_index_is_decimal(self):
        self.assertEqual(compile_selector('users[0001]').steps[0].index,1)

    def test_large_index_is_absent_without_allocation(self):
        selector=compile_selector('users['+'9'*300+']')
        self.assertEqual(select_one(self.fixture(),selector).kind,'absent')

    def test_replacement_keeps_original_tree_and_siblings(self):
        root=self.fixture();changed=replace_one(root,compile_selector('users[0] > name'),N.scalar('Updated'))
        self.assertEqual(changed.kind,'replaced')
        self.assertEqual(select_one(root,compile_selector('users[0] > name')).node,N.scalar('Lina'))
        self.assertEqual(select_one(changed.node,compile_selector('users[0] > name')).node,N.scalar('Updated'))
        self.assertIs(changed.node.value[1][1],root.value[1][1])
        old_users=root.value[0][1];new_users=changed.node.value[0][1]
        self.assertIs(old_users.value[1],new_users.value[1])

    def test_replacement_missing_and_ambiguous(self):
        root=self.fixture()
        self.assertEqual(replace_one(root,compile_selector('missing'),N.scalar(0)).kind,'missing')
        self.assertEqual(replace_one(root,compile_selector('users > *'),N.scalar(0)).kind,'ambiguous')
        self.assertEqual(locate(root,compile_selector('users > * > name'))[0].node,N.scalar('Lina'))

    def test_equal_nodes_at_distinct_locations_remain_multiple_matches(self):
        node=N.scalar(42);root=N.sequence(node,node)
        result=select_one(root,compile_selector('*'))
        self.assertEqual(result.kind,'ambiguous')
        self.assertEqual(len(result.matches),2)
        self.assertIs(result.matches[0].node,result.matches[1].node)

    def test_tree_numbers_are_exact_finite_decimals(self):
        self.assertEqual(N.scalar(Fraction(3,10)).value,Fraction(3,10))
        self.assertEqual(N.scalar(10**100).value,Fraction(10**100))
        with self.assertRaises(ValueError):N.scalar(Fraction(1,3))
        with self.assertRaises(TypeError):N.scalar(0.1)

    def test_object_keys_are_unique(self):
        with self.assertRaises(ValueError):N.object(('a',N.scalar(1)),('a',N.scalar(2)))

    def test_traversal_budget_is_explicit(self):
        root=N.sequence(*[N.scalar(i) for i in range(10)])
        with self.assertRaises(ValueError):locate(root,compile_selector('*'),budget=5)

    def test_deep_replacement_uses_iterative_paths(self):
        root=N.scalar(1)
        for _ in range(200):root=N.object(('child',root))
        selector=compile_selector(' > '.join(['child']*200))
        result=replace_one(root,selector,N.scalar(42))
        self.assertEqual(select_one(result.node,selector).node,N.scalar(42))
        self.assertEqual(select_one(root,selector).node,N.scalar(1))


if __name__=='__main__':unittest.main()
