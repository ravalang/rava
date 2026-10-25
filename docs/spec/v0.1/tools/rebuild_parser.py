"""Regenerate the standalone syntax parser from grammar.lark.
Maintainer dependency: Lark 1.3.1.
"""
from pathlib import Path
import hashlib
import json
from lark import Lark, __version__
from lark.indenter import Indenter
from lark.parsers.lalr_analysis import LALR_Analyzer
from lark.tools.standalone import gen_standalone
from layout import HeaderLayout

ROOT = Path(__file__).resolve().parent.parent
class RavaIndenter(HeaderLayout, Indenter):
    NL_type = '_NL'
    OPEN_PAREN_types = ['LPAR', 'LSQB', 'LBRACE']
    CLOSE_PAREN_types = ['RPAR', 'RSQB', 'RBRACE']
    INDENT_type = '_INDENT'
    DEDENT_type = '_DEDENT'
    tab_len = 8

def main():
    if __version__ != '1.3.1':
        raise RuntimeError('Use the pinned generator Lark 1.3.1, not ' + __version__)
    grammar = (ROOT / 'grammar.lark').read_text(encoding='utf-8')
    parser = Lark(grammar, parser='lalr', postlex=RavaIndenter(),
                  maybe_placeholders=False, propagate_positions=True)
    analysis = LALR_Analyzer(parser.parser.parser.parser_conf, strict=True)
    analysis.compute_lalr()
    # The standalone consumer supplies its own matching Indenter. Do not pickle
    # this builder module's class into the generated parser tables.
    parser.options.postlex = None
    target = ROOT / 'tools' / 'generated_parser.py'
    with target.open('w', encoding='utf-8') as stream:
        gen_standalone(parser, out=stream, compress=False)
    metadata = {
        'generator': 'Lark', 'version': __version__,
        'grammar_sha256': hashlib.sha256((ROOT / 'grammar.lark').read_bytes()).hexdigest(),
        'parser_sha256': hashlib.sha256(target.read_bytes()).hexdigest(),
        'lalr_conflicts': 0,
        'strict_syntactic_analysis': 'passed',
        'exhaustive_regex_collision_analysis': 'not performed; interegular not installed',
        'purpose': 'source-envelope syntax only; no typing, native-format body validation, or execution'
    }
    (ROOT / 'tools' / 'parser-build.json').write_text(
        json.dumps(metadata, indent=2) + '\n', encoding='utf-8')
    print(json.dumps(metadata, indent=2))

if __name__ == '__main__':
    main()
