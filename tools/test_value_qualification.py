"""Source-generation and canonical-grammar checks for String and pipeline cases."""
import random
import re
import sys
from pathlib import Path
import unittest
from value_qualification import SEED,literal,string_expression,value_cases


def decode_literal(token):
    body=token[1:-1]
    escapes={'n':'\n','r':'\r','t':'\t','"':'"','\\':'\\'}
    return re.sub(r'\\(?:u\{([0-9a-fA-F]+)\}|([nrt"\\]))',
                  lambda match:chr(int(match.group(1),16)) if match.group(1) else escapes[match.group(2)],body)


class ValueFixtureTests(unittest.TestCase):
    def test_literal_round_trip(self):
        rng=random.Random(SEED)
        for _ in range(1024):
            points=[rng.randrange(0x110000) for _ in range(32)]
            value=''.join(chr(point) for point in points if not 0xD800<=point<=0xDFFF)
            for escaped in [False,True]:
                self.assertEqual(decode_literal(literal(value,escaped)),value)
        self.assertEqual(decode_literal(literal('\\n \\u{41}')), '\\n \\u{41}')
        with self.assertRaises(ValueError):literal('\ud800')

    def test_generation_is_repeatable(self):
        a,b=random.Random(SEED),random.Random(SEED)
        self.assertEqual([string_expression(a) for _ in range(100)],[string_expression(b) for _ in range(100)])

    def test_fixtures_match_canonical_grammar(self):
        root=Path(__file__).resolve().parent.parent
        sys.path.insert(0,str(root/'docs/spec/v0.1/tools'))
        import check_spec
        parser=check_spec.create_parser()
        cases=value_cases()
        self.assertEqual(len(cases),len({case.name for case in cases}))
        for case in cases:
            with self.subTest(case=case.name):
                if case.diagnostic=='E_PARSE':
                    with self.assertRaises((check_spec.gp.UnexpectedInput,check_spec.gp.DedentError,check_spec.LexicalError)):
                        check_spec.parse_source(parser,case.source.decode())
                else:check_spec.parse_source(parser,case.source.decode())
        rng=random.Random(SEED)
        for _ in range(128):
            expression,_=string_expression(rng)
            check_spec.parse_source(parser,'def main() ret String =\n  return '+expression+'\n')


if __name__=='__main__':unittest.main()
