"""Dependency-free checks for Rava's specification package.

Checks source syntax, fixture registration, rule identities, and executable
semantic reference models.
"""
from pathlib import Path
import argparse
import hashlib
import io
import json
import re
import sys
import unittest

import generated_parser as gp
from layout import HeaderLayout, LayoutError

ROOT = Path(__file__).resolve().parent.parent

class LexicalError(ValueError):
    pass

class RavaIndenter(HeaderLayout, gp.Indenter):
    NL_type = '_NL'
    OPEN_PAREN_types = ['LPAR', 'LSQB', 'LBRACE']
    CLOSE_PAREN_types = ['RPAR', 'RSQB', 'RBRACE']
    INDENT_type = '_INDENT'
    DEDENT_type = '_DEDENT'
    tab_len = 8

def lexical_check(source):
    """Validate UTF-8 representability and scalar escapes without parsing format bodies."""
    try:
        source.encode('utf-8', errors='strict')
    except UnicodeError as exc:
        raise LexicalError('Source contains a non-scalar character') from exc
    i = 0
    while i < len(source):
        if source[i] == '\t':
            raise LexicalError('Tab outside literal content')
        if source[i] == '#':
            end = source.find('\n', i)
            end = len(source) if end < 0 else end
            if '\t' in source[i:end]:
                raise LexicalError('Tab in a source comment')
            i = end
            continue
        template = re.match(r'(json|html|markdown|jsx)"""', source[i:])
        if template:
            end = source.find('"""', i + template.end())
            if end < 0:
                raise LexicalError('Unterminated native-format literal')
            i = end + 3
            continue
        text_prefix = source.startswith('text"', i)
        literal_prefix = source.startswith('literal"', i)
        if source[i] == '"' or text_prefix or literal_prefix:
            i += 4 if text_prefix else 7 if literal_prefix else 0
            multiline = source.startswith('"""', i)
            i += 3 if multiline else 1
            while True:
                if i >= len(source):
                    raise LexicalError('Unterminated string')
                c = source[i]
                if multiline and source.startswith('"""', i):
                    i += 3
                    break
                if c == '"':
                    i += 1
                    if not multiline:
                        break
                    continue
                if c in '\r\n' and not multiline:
                    raise LexicalError('Literal newline in a single-line string')
                if c != '\\':
                    i += 1
                    continue
                if i + 1 >= len(source):
                    raise LexicalError('Unterminated string escape')
                esc = source[i+1]
                if esc in '"\\nrt':
                    i += 2
                    continue
                if esc == 'u':
                    m = re.match(r'\\u\{([0-9a-fA-F]{1,6})\}', source[i:])
                    if m:
                        scalar = int(m.group(1), 16)
                        if scalar <= 0x10FFFF and not 0xD800 <= scalar <= 0xDFFF:
                            i += len(m.group(0))
                            continue
                raise LexicalError('Invalid escape at character ' + str(i))
            continue
        i += 1

def normalize_source(source):
    """Layout normalization; literal contents remain untouched."""
    # CRLF inside literal content is meaningful, so protect complete literals.
    chunks = []
    pattern = re.compile(r'(?:json|html|markdown|jsx)""".*?"""|(?:text|literal)?"""(?:[^"\\]|\\.|"(?!""))*"""|(?:text|literal)?"(?:[^"\\\r\n]|\\.)*"', re.S)
    cursor = 0
    for match in pattern.finditer(source):
        chunks.append(source[cursor:match.start()].replace('\r\n', '\n').replace('\r', '\n'))
        chunks.append(match.group(0))
        cursor = match.end()
    chunks.append(source[cursor:].replace('\r\n', '\n').replace('\r', '\n'))
    out = ''.join(chunks)
    return out if out.endswith('\n') else out + '\n'

def create_parser():
    return gp.Lark_StandAlone(postlex=RavaIndenter())

def parse_source(parser, source):
    lexical_check(source)
    try:
        tree = parser.parse(normalize_source(source))
    except LayoutError as error:
        raise LexicalError(str(error)) from error
    validate_rule_continuations(tree)
    return tree

def validate_rule_continuations(tree, in_rule=False):
    """Check the contextual syntax of shared subjects over the parsed tree."""
    if not isinstance(tree, gp.Tree):
        return
    if tree.data == 'lambda_block':
        in_rule = False
    if tree.data == 'rule_decl':
        for child in tree.children:
            validate_rule_continuations(child, True)
        return
    if tree.data == 'and_expr':
        eligible = False
        for child in tree.children:
            if isinstance(child, gp.Tree) and child.data == 'shared_comparison':
                if not in_rule or not eligible:
                    raise LexicalError('Write the subject of this comparison')
                for operand in child.children[1:]:
                    validate_rule_continuations(operand, in_rule)
                eligible = True
            else:
                validate_rule_continuations(child, in_rule)
                eligible = direct_subject_comparison(child)
        return
    for child in tree.children:
        validate_rule_continuations(child, in_rule)

def direct_subject_comparison(tree):
    if not isinstance(tree, gp.Tree) or tree.data != 'comparison' or len(tree.children) != 3:
        return False
    subject = tree.children[0]
    while isinstance(subject, gp.Tree) and subject.data == 'grouped':
        subject = subject.children[0]
    return isinstance(subject, gp.Tree) and subject.data == 'subject'

def run_checks():
    failures = []
    report = {'scope': 'syntax and semantic reference-model checks'}
    metadata = json.loads((ROOT/'tools/parser-build.json').read_text(encoding='utf-8'))
    for name, key in [('grammar.lark','grammar_sha256'),('tools/generated_parser.py','parser_sha256')]:
        actual = hashlib.sha256((ROOT/name).read_bytes()).hexdigest()
        if actual != metadata[key]:
            failures.append('Build hash differs: ' + name)
    report['parser_build'] = metadata
    parser = create_parser()
    for folder, expectation, report_key in [
        ('examples',True,'example_modules_parsed'),
        ('conformance/static-negative',True,'semantic_negative_cases_syntax_parsed'),
        ('conformance/syntax-negative',False,'syntax_negative_cases_rejected')]:
        passed = []
        for path in sorted((ROOT/folder).glob('*.rava')):
            try:
                parse_source(parser, path.read_text(encoding='utf-8'))
                accepted = True
            except (gp.UnexpectedInput, gp.DedentError, LexicalError) as exc:
                accepted = False
            if accepted == expectation:
                passed.append(str(path.relative_to(ROOT)))
            else:
                failures.append(('Unexpected acceptance: ' if accepted else 'Unexpected rejection: ') + str(path.relative_to(ROOT)))
        report[report_key] = len(passed)
        if not passed:
            failures.append('No passing fixtures in ' + folder)
    narrative_cases = json.loads((ROOT/'conformance/narrative-predicates.json').read_text(encoding='utf-8'))
    narrative_passed = 0
    for case in narrative_cases:
        try:
            parse_source(parser, case['source'])
            accepted = True
        except (gp.UnexpectedInput, gp.DedentError, LexicalError):
            accepted = False
        if accepted == case['accepted']:
            narrative_passed += 1
        else:
            failures.append('Narrative predicate acceptance differs: ' + case['source'])
    report['narrative_predicate_cases'] = narrative_passed
    concept_cases = json.loads((ROOT/'conformance/source-concepts.json').read_text(encoding='utf-8'))
    concept_passed = 0
    for case in concept_cases:
        try:
            parse_source(parser, case['source'])
            accepted = True
        except (gp.UnexpectedInput, gp.DedentError, LexicalError):
            accepted = False
        if accepted == case['accepted']:
            concept_passed += 1
        else:
            failures.append('Source concept acceptance differs: ' + case['source'])
    report['source_concept_cases'] = concept_passed
    fences = 0
    for path in sorted(ROOT.glob('*.md')):
        for index, source in enumerate(re.findall(r'^```rava\n(.*?)^```\s*$', path.read_text(encoding='utf-8'), re.M|re.S), 1):
            try:
                parse_source(parser,source)
                fences += 1
            except Exception as exc:
                failures.append('Rava fence ' + path.name + ':' + str(index) + ': ' + str(exc))
    report['normative_rava_fences_parsed'] = fences
    lexical_cases = json.loads((ROOT/'conformance/lexical-cases.json').read_text(encoding='utf-8'))
    lexical_passed = 0
    for case in lexical_cases:
        try:
            parse_source(parser,case['source'])
            accepted=True
        except (gp.UnexpectedInput, gp.DedentError, LexicalError):
            accepted=False
        if accepted == case['accept']:
            lexical_passed += 1
        else:
            failures.append('Lexical fixture: ' + case['name'])
    report['additional_lexical_cases_passed'] = lexical_passed
    rules = re.findall(r'\*\*(R\d{3}) —', (ROOT/'SPECIFICATION.md').read_text(encoding='utf-8'))
    expected_rules = ['R%03d'%n for n in range(1,77)]
    if rules != expected_rules:
        failures.append('Rule identity/order mismatch')
    report['numbered_rules_checked'] = len(rules)
    expectations = json.loads((ROOT/'conformance/static-expectations.json').read_text(encoding='utf-8'))
    # Manifest may carry explanatory metadata as well as the cases.
    cases = expectations['cases'] if isinstance(expectations,dict) else expectations
    files = {p.name for p in (ROOT/'conformance/static-negative').glob('*.rava')}
    registered = {Path(c['path']).name for c in cases}
    if registered != files:
        failures.append('Static obligation manifest and fixture files differ')
    for c in cases:
        if c['rule'] not in expected_rules:
            failures.append('Unknown static obligation rule: ' + str(c))
    report['source_semantic_rejection_tests_executed'] = 0
    report['source_semantic_obligations_registered'] = len(cases)
    import test_semantics
    test_semantics.Contracts.checks = 0
    stream = io.StringIO()
    result = unittest.TextTestRunner(stream=stream,verbosity=2).run(
        unittest.defaultTestLoader.loadTestsFromTestCase(test_semantics.Contracts))
    report['semantic_model_test_methods_run'] = result.testsRun
    report['semantic_model_assertions'] = test_semantics.Contracts.checks
    report['semantic_model_success'] = result.wasSuccessful()
    report['semantic_model_test_names'] = [n for n in dir(test_semantics.Contracts) if n.startswith('test_')]
    if not result.wasSuccessful():
        failures.append(stream.getvalue())
    report['not_verified'] = [
        'Full Rava source type/effect/control checking',
        'Rava source execution, Rust compiler/runtime, or optimized backend',
        'Native-format body compilers and complete format profiles',
        'OS capability enforcement, actual persistence, services, UI, or task runtime',
        'Full type-system soundness proof or exhaustive consistency proof of all prose',
        'Exhaustive lexer regex collision analysis']
    report['failures'] = failures
    report['success'] = not failures
    return report

def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('--report', type=Path, help='Explicit optional JSON evidence destination')
    args = cli.parse_args()
    report = run_checks()
    rendered = json.dumps(report,indent=2) + '\n'
    if args.report:
        args.report.parent.mkdir(parents=True,exist_ok=True)
        args.report.write_text(rendered,encoding='utf-8')
    print(rendered)
    return 0 if report['success'] else 1

if __name__ == '__main__':
    raise SystemExit(main())
