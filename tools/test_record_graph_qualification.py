"""Canonical grammar and independent expected values for the record suite."""
from pathlib import Path
import random
import sys
import unittest
from record_graph_qualification import SEED,record_cases,generated_record,diagnostic_cases,runtime_cases

def evaluate_record_tree(tree):
    layouts={}
    for declaration in tree.find_data('record_decl'):
        layouts[str(declaration.children[0])]=[str(f.children[0]) for f in declaration.children[1:]]
    environment={}
    def value(node):
        if hasattr(node,'type'):
            if node.type=='INT':return int(str(node).replace('_',''),16 if str(node).startswith('0x') else 10)
            if node.type=='NAME':return environment[str(node)]
            raise AssertionError('unexpected generated token '+node.type)
        if node.data=='grouped':return value(node.children[0])
        if node.data=='negate':return -value(node.children[0])
        if node.data=='record_value':
            kind=str(node.children[0].children[0])
            fields={str(field.children[0]):value(field.children[1]) for field in node.children[1:]}
            assert set(fields)==set(layouts[kind])
            return kind,fields
        if node.data=='postfix':
            result=value(node.children[0])
            for projection in node.children[1:]:result=result[1][str(projection.children[0])]
            return result
        if node.data=='sum_expr':
            assert len(node.children)==3 and node.children[1].data=='add_op'
            return value(node.children[0])+value(node.children[2])
        if node.data=='product':
            assert len(node.children)==3 and node.children[1].data=='mul_op'
            return value(node.children[0])*value(node.children[2])
        raise AssertionError('unexpected generated expression '+str(node.data))
    definition=next(tree.find_data('definition'))
    suite=definition.children[-1]
    for statement in suite.children:
        if statement.data=='let_stmt':environment[str(statement.children[0])]=value(statement.children[-1])
        elif statement.data=='return_stmt':return value(statement.children[0])
        else:raise AssertionError('unexpected generated statement')
    raise AssertionError('generated function lacks return')


class RecordFixtures(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0,str(Path(__file__).resolve().parent.parent/'docs/spec/v0.1/tools'))
        import check_spec
        cls.reference=check_spec;cls.parser=check_spec.create_parser()

    def test_unique_cases_and_expected_results(self):
        cases=record_cases();self.assertEqual(len(cases),len({c.name for c in cases}))
        for c in cases:
            self.assertNotEqual(c.output is None,c.diagnostic is None,c.name)
            self.assertTrue(c.rules)

    def test_canonical_source_fixtures(self):
        errors=(self.reference.gp.UnexpectedInput,self.reference.gp.DedentError,self.reference.LexicalError)
        for c in record_cases():
            with self.subTest(case=c.name):
                if c.diagnostic=='E_PARSE' or c.name=='record_field_name_case':
                    with self.assertRaises(errors):self.reference.parse_source(self.parser,c.source.decode())
                else:self.reference.parse_source(self.parser,c.source.decode())

    def test_grouped_record_fields_and_projection_keep_precedence(self):
        source = ('type Box has\n  value of Int\ndef main() ret Int =\n'
                  '  let box be Box {value: (2 + 3) * 4}\n'
                  '  return ((box).value + 1) * 2\n')
        tree = self.reference.parse_source(self.parser, source)
        self.assertEqual(evaluate_record_tree(tree), 42)

    def test_generated_values_and_syntax(self):
        rng=random.Random(SEED)
        for index in range(1024):
            result=generated_record(rng,index);self.assertEqual(result.case.output,f'{result.expected()}\n')
            tree=self.reference.parse_source(self.parser,result.case.source.decode())
            self.assertEqual(evaluate_record_tree(tree),result.expected())

    def test_diagnostic_and_runtime_sources_follow_grammar(self):
        for name,text,code,token in diagnostic_cases():
            with self.subTest(name=name):
                self.assertIn(token,text.encode());self.reference.parse_source(self.parser,text)
        for name,text,limits,status,expected,message in runtime_cases():
            with self.subTest(name=name):
                self.reference.parse_source(self.parser,text)
                self.assertTrue(all(int(value)>0 for value in limits.values()))
                self.assertIn(status,(0,70))

    def test_generation_is_reproducible(self):
        a,b=random.Random(SEED),random.Random(SEED)
        self.assertEqual([generated_record(a,i) for i in range(100)],[generated_record(b,i) for i in range(100)])

if __name__=='__main__':unittest.main()
