#!/usr/bin/env python3
"""Independent, bounded evaluator for canonical pure Rava functional source.

This development oracle consumes the canonical parser, not Rust ASTs or core IR.
Execution uses explicit tasks and lexical completion markers.
"""
from __future__ import annotations
from dataclasses import dataclass, field
from fractions import Fraction
from pathlib import Path
import re
import sys
from typing import Any, Dict, Iterable, List, Optional, Sequence, Tuple

SPEC_TOOLS = Path(__file__).resolve().parent.parent / 'docs/spec/v0.1/tools'
if str(SPEC_TOOLS) not in sys.path:
    sys.path.insert(0, str(SPEC_TOOLS))
import check_spec  # noqa: E402


class OracleError(ValueError):
    """A source construct or runtime condition unsupported by this oracle."""


class OracleLimit(OracleError):
    """The explicit execution or output budget was exhausted."""


@dataclass(frozen=True)
class Node:
    op: str
    args: Tuple[Any, ...] = ()


@dataclass(frozen=True)
class RecordValue:
    owner: str
    fields: Tuple[Tuple[str, Any], ...]


@dataclass(frozen=True)
class VariantValue:
    owner: str
    case: str
    payload: Any = None
    has_payload: bool = False


@dataclass(frozen=True)
class PairValue:
    left: Any
    right: Any


@dataclass(frozen=True)
class ListValue:
    storage: Tuple[Any, ...]
    offset: int = 0

    def __len__(self) -> int:
        return len(self.storage) - self.offset

    def items(self) -> Iterable[Any]:
        for i in range(self.offset, len(self.storage)):
            yield self.storage[i]

    def head(self) -> Any:
        if not len(self):
            raise OracleError('head of an empty List')
        return self.storage[self.offset]

    def tail(self) -> 'ListValue':
        if not len(self):
            raise OracleError('tail of an empty List')
        return ListValue(self.storage, self.offset + 1)


@dataclass(frozen=True)
class Ordinal:
    kind: str
    value: int


@dataclass(frozen=True)
class FunctionValue:
    name: str
    parameters: Tuple[Tuple[str, str], ...]
    body: Tuple[Node, ...]
    captures: Dict[str, Any] = field(default_factory=dict, compare=False)


@dataclass(frozen=True)
class PrimitiveFunction:
    name: str
    labels: Tuple[str, ...]


PRIMITIVE_LABELS = {
    'as number': ('value',), 'concatenate': ('left', 'right'),
    'as natural': ('value',), 'index': ('value',), 'position': ('value',),
    'as index': ('value',), 'as position': ('value',), 'size': ('of',),
    'append': ('value', 'to'), 'concatenate lists': ('left', 'right'),
    'total': ('in',), 'average': ('in',), 'minimum': ('in',), 'maximum': ('in',),
    'map outcomes': ('in', 'using'), 'process sequentially': ('in', 'using'),
}


@dataclass
class RepeatContext:
    name: str
    body: Tuple[Node, ...]
    env: Dict[str, Any]
    tail: bool
    base: int


@dataclass
class ForContext:
    name: str
    ordinal: Optional[Tuple[str, str]]
    values: ListValue
    body: Tuple[Node, ...]
    env: Dict[str, Any]
    base: int
    index: int = 0


ABSENT = VariantValue('Option', 'absent')
UNIT = None


def present(value: Any) -> VariantValue:
    return VariantValue('Option', 'present', value, True)


def perfect(value: Any) -> VariantValue:
    return VariantValue('Outcome', 'perfect', value, True)


def imperfect(value: Any) -> VariantValue:
    return VariantValue('Outcome', 'imperfect', value, True)


def decode_string(raw: str) -> str:
    prefix = 5 if raw.startswith('text"') else 1
    text = raw[prefix:-1]
    out: List[str] = []
    i = 0
    replacements = {'n': '\n', 'r': '\r', 't': '\t', '"': '"', '\\': '\\'}
    while i < len(text):
        if text[i] != '\\':
            out.append(text[i]); i += 1
        elif text[i + 1] == 'u':
            end = text.index('}', i + 3)
            out.append(chr(int(text[i + 3:end], 16))); i = end + 1
        else:
            out.append(replacements[text[i + 1]]); i += 2
    return ''.join(out)


def quote_string(value: str) -> str:
    out = ['"']
    for char in value:
        if char in {'"', '\\', '\n', '\r', '\t'}:
            out.append({'"': '\\"', '\\': '\\\\', '\n': '\\n', '\r': '\\r', '\t': '\\t'}[char])
        elif ord(char) < 32 or 0x7f <= ord(char) < 0xa0:
            out.append('\\u{' + format(ord(char), 'x') + '}')
        else:
            out.append(char)
    return ''.join(out) + '"'


def structural_equal(left: Any, right: Any) -> bool:
    work = [(left, right)]
    seen = set()
    while work:
        a, b = work.pop()
        if isinstance(a, (FunctionValue, PrimitiveFunction)) or isinstance(b, (FunctionValue, PrimitiveFunction)):
            raise OracleError('function values have no structural equality')
        if type(a) is not type(b):
            return False
        if isinstance(a, (RecordValue, VariantValue, PairValue, ListValue)):
            identity = (id(a), id(b))
            if identity in seen:
                continue
            seen.add(identity)
        if isinstance(a, RecordValue):
            if a.owner != b.owner or [f[0] for f in a.fields] != [f[0] for f in b.fields]:
                return False
            work.extend((x[1], y[1]) for x, y in zip(a.fields, b.fields))
        elif isinstance(a, VariantValue):
            if (a.owner, a.case, a.has_payload) != (b.owner, b.case, b.has_payload):
                return False
            if a.has_payload:
                work.append((a.payload, b.payload))
        elif isinstance(a, PairValue):
            work.extend([(a.left, b.left), (a.right, b.right)])
        elif isinstance(a, ListValue):
            if len(a) != len(b):
                return False
            work.extend(zip(a.items(), b.items()))
        elif a != b:
            return False
        if len(seen) > 1_000_000:
            raise OracleLimit('structural equality work limit')
    return True


def number_text(value: Fraction) -> str:
    """A Number as Rava shows it: its exact decimal when the expansion ends, else its fraction."""
    rest, twos, fives = value.denominator, 0, 0
    while rest % 2 == 0:
        rest, twos = rest // 2, twos + 1
    while rest % 5 == 0:
        rest, fives = rest // 5, fives + 1
    if rest != 1:
        return f'{value.numerator}/{value.denominator}'
    scale = max(twos, fives)
    digits = str(abs(value.numerator) * 2 ** (scale - twos) * 5 ** (scale - fives))
    sign = '-' if value < 0 else ''
    if scale == 0:
        return sign + digits
    digits = digits.rjust(scale + 1, '0')
    return f'{sign}{digits[:-scale]}.{digits[-scale:]}'


def render(value: Any, limit: int = 4 * 1024 * 1024) -> str:
    if value is None:
        return ''
    if isinstance(value, str):
        return value + '\n'
    result: List[str] = []
    work = [('value', value)]
    size = 0
    visits = 0
    while work:
        kind, item = work.pop()
        visits += 1
        if visits > 1_000_000:
            raise OracleLimit('render work limit')
        if kind == 'text':
            text = item
        elif item is None:
            text = '()'
        elif type(item) is bool:
            text = 'true' if item else 'false'
        elif isinstance(item, str):
            text = quote_string(item)
        elif isinstance(item, Fraction):
            text = number_text(item)
        elif isinstance(item, int):
            text = str(item)
        elif isinstance(item, Ordinal):
            text = str(item.value)
        elif isinstance(item, (FunctionValue, PrimitiveFunction)):
            text = '<function ' + item.name + '>'
        elif isinstance(item, VariantValue):
            name = item.case if item.owner in {'Option', 'Outcome'} else item.owner + '.' + item.case
            text = name
            if item.has_payload:
                text += '('
                work.extend([('text', ')'), ('value', item.payload)])
        elif isinstance(item, RecordValue):
            text = item.owner + ' { '
            work.append(('text', ' }'))
            for i, (name, child) in reversed(list(enumerate(item.fields))):
                if i + 1 < len(item.fields):
                    work.append(('text', ', '))
                work.extend([('value', child), ('text', name + ': ')])
        elif isinstance(item, PairValue):
            text = '('
            work.extend([('text', ')'), ('value', item.right), ('text', ', '), ('value', item.left)])
        elif isinstance(item, ListValue):
            text = '['
            work.append(('text', ']'))
            items = list(item.items())
            for i, child in reversed(list(enumerate(items))):
                if i + 1 < len(items):
                    work.append(('text', ', '))
                work.append(('value', child))
        else:
            raise OracleError('cannot render ' + type(item).__name__)
        size += len(text.encode('utf-8'))
        if size > limit:
            raise OracleLimit('render byte limit')
        result.append(text)
    return ''.join(result) + '\n'


def oracle_parser():
    """Keep the propagation token in this oracle's tree callbacks.

    The pinned canonical tables inline a one-child postfix after filtering its
    punctuation. Retaining QMARK preserves the execution operation while keeping
    the original parse table and accepted language unchanged.
    """
    parser = check_spec.create_parser()
    callbacks = parser._callbacks
    for rule in parser.rules:
        if rule.origin.name == 'postfix':
            rule.options.keep_all_tokens = True
    parser._prepare_callbacks()
    callbacks.clear()
    callbacks.update(parser._callbacks)
    parser._callbacks = callbacks
    return parser


class Reader:
    """Convert a canonical parse tree into independent execution nodes."""
    def __init__(self, source: str):
        check_spec.lexical_check(source)
        self.source = check_spec.normalize_source(source)
        self.tree = check_spec.parse_source(oracle_parser(), self.source)
        self.functions: Dict[str, FunctionValue] = {}
        self.records: Dict[str, Tuple[str, ...]] = {}
        self.cases: Dict[str, Tuple[str, str, bool]] = {}
        self.ambiguous = set()
        self.aliases: Dict[str, str] = {}
        self.enum_order: Dict[str, Tuple[str, ...]] = {}
        self.constants: List[Node] = []
        self._load()

    def text(self, node: Any) -> str:
        if hasattr(node, 'meta'):
            return self.source[node.meta.start_pos:node.meta.end_pos].strip()
        return str(node)

    @staticmethod
    def kind(node: Any) -> Optional[str]:
        return str(node.data) if hasattr(node, 'data') else None

    @staticmethod
    def children(node: Any) -> List[Any]:
        return [x for x in node.children if x is not None]

    def name(self, node: Any) -> str:
        return ' '.join(self.text(node).strip('`').split())

    def _load(self) -> None:
        declarations = self.children(self.tree)
        # The public modifier is represented by a declaration wrapper.
        expanded = []
        for node in declarations:
            if self.kind(node) in {'public_decl', 'declaration'}:
                expanded.extend(self.children(node))
            else:
                expanded.append(node)
        for node in expanded:
            k = self.kind(node)
            c = self.children(node)
            if k == 'record_decl':
                self.records[str(c[0])] = tuple(str(x.children[0]) for x in c[1:] if self.kind(x) == 'field_decl')
            elif k == 'variant_decl':
                owner = str(c[0]); names = []
                nullary = True
                for case in c[1:]:
                    if self.kind(case) != 'variant_field':
                        continue
                    cc = self.children(case); name = str(cc[0]); has = len(cc) > 1
                    names.append(name); nullary &= not has
                    descriptor = (owner, name, has)
                    self.cases[owner + '.' + name] = descriptor
                    if name in self.cases:
                        self.ambiguous.add(name)
                    self.cases[name] = descriptor
                if nullary:
                    self.enum_order[owner] = tuple(names)
            elif k == 'alias_decl':
                target = self.text(c[-1])
                self.aliases[str(c[0])] = target
            elif k == 'definition':
                fun = self.function(node)
                self.functions[fun.name] = fun
            elif k == 'constant_decl':
                self.constants.append(Node('let', (str(c[0]), self.expr(c[-1]))))
            elif k not in {'domain_decl', 'domain'}:
                raise OracleError('unsupported top-level form ' + str(k))
        self.cases.update({'ArithmeticIssue.DivisionByZero': ('ArithmeticIssue', 'DivisionByZero', False),
                           'RangeIssue.Negative': ('RangeIssue', 'Negative', False),
                           'RangeIssue.ZeroPosition': ('RangeIssue', 'ZeroPosition', False),
                           'RangeIssue.OutOfRange': ('RangeIssue', 'OutOfRange', False)})

    def parameters(self, node: Optional[Any]) -> Tuple[Tuple[str, str], ...]:
        if node is None:
            return ()
        out = []
        for p in self.children(node):
            c = self.children(p)
            label = self.name(c[0])
            internal = str(c[1]) if len(c) == 3 else label
            out.append((label, internal))
        return tuple(out)

    def function(self, node: Any) -> FunctionValue:
        c = self.children(node)
        named = self.kind(node) == 'definition'
        name = self.name(c[0]) if named else '<closure>'
        params = next((x for x in c if self.kind(x) == 'params'), None)
        body = next(x for x in c if self.kind(x) == 'suite')
        return FunctionValue(name, self.parameters(params), self.suite(body))

    def suite(self, tree: Any) -> Tuple[Node, ...]:
        return tuple(self.statement(x) for x in self.children(tree))

    def statement(self, tree: Any) -> Node:
        k = self.kind(tree); c = self.children(tree)
        if k == 'let_stmt':
            return Node('let', (str(c[0]), self.expr(c[-1])))
        if k in {'return_stmt', 'yield_stmt', 'perform_stmt', 'next_stmt', 'finish_stmt'}:
            return Node(k[:-5], (self.expr(c[-1]),))
        if k in {'skip_stmt', 'stop_stmt'}:
            return Node(k[:-5])
        if k == 'match_block':
            return Node('perform', (self.expr(tree),))
        if k == 'for_stmt':
            name = str(c[0]); i = 1; ordinal = None
            if self.kind(c[i]) == 'index_binding':
                ordinal = ('Position' if self.text(c[i]).startswith('at') else 'Index', str(c[i].children[0])); i += 1
            return Node('for', (name, ordinal, self.expr(c[i]), self.suite(c[i + 1])))
        raise OracleError('unsupported statement ' + str(k))

    def pattern(self, tree: Any) -> Node:
        k = self.kind(tree)
        if k is None:
            return Node('literal', (self.expr(tree).args[0],))
        c = self.children(tree)
        if k == 'wildcard_pattern':
            return Node('anything')
        if k == 'empty_pattern':
            return Node('empty')
        if k == 'negative_integer_pattern':
            return Node('literal', (-int(str(c[0]).replace('_', ''), 0 if str(c[0]).startswith('0x') else 10),))
        if k in {'absent_pattern', 'present_pattern', 'perfect_pattern', 'imperfect_pattern'}:
            return Node('case', (k[:-8], str(c[0]) if c else None))
        if k == 'variant_pattern':
            return Node('case', (self.name(c[0]), str(c[1]) if len(c) > 1 else None))
        if k == 'pair_pattern':
            return Node('pair', (str(c[0]), str(c[1])))
        if k == 'list_cons_pattern':
            return Node('cons', (str(c[0]), str(c[1])))
        if k == 'record_pattern':
            return Node('fields', (tuple((str(x.children[0]), str(x.children[1])) for x in c),))
        if k in {'true', 'false', 'unit'}:
            return Node('literal', (self.expr(tree).args[0],))
        raise OracleError('unsupported pattern ' + str(k))

    def expr(self, tree: Any) -> Node:
        k = self.kind(tree)
        if k is None:
            typ = str(tree.type)
            if typ == 'INT':
                raw = str(tree).replace('_', '')
                return Node('const', (int(raw, 16 if raw.startswith('0x') else 10),))
            if typ == 'NUMBER':
                return Node('const', (Fraction(str(tree).replace('_', '')),))
            if typ in {'STRING', 'TEXT'}:
                return Node('const', (decode_string(str(tree)),))
            if typ == 'NAME':
                return Node('name', (str(tree),))
            raise OracleError('unsupported token ' + typ)
        c = self.children(tree)
        if k == 'grouped':
            return self.expr(c[0])
        if k in {'unit', 'true', 'false'}:
            return Node('const', ({'unit': None, 'true': True, 'false': False}[k],))
        if k == 'subject':
            return Node('name', ('it',))
        if k == 'subject_property':
            return Node('project', (Node('name', ('it',)), str(c[0])))
        if k == 'absent_value':
            return Node('const', (ABSENT,))
        if k == 'nullary_variant':
            return Node('construct', (self.name(c[0]), None))
        if k == 'construction':
            return Node('construct', (self.name(c[0]), self.expr(c[1])))
        if k == 'record_value':
            fields = tuple((str(x.children[0]), self.expr(x.children[1])) for x in c[1:])
            return Node('record', (self.name(c[0]), fields))
        if k == 'list_literal':
            return Node('list', (tuple(self.expr(x) for x in c),))
        if k == 'pair_value':
            return Node('pair', (self.expr(c[0]), self.expr(c[1])))
        if k == 'function_reference':
            return Node('reference', (self.name(c[0]),))
        if k == 'lambda_block':
            return Node('lambda', (self.function(tree),))
        if k == 'call_expr':
            name = self.name(c[0])
            args = self.children(c[1]) if len(c) > 1 else []
            return Node('call', (name, tuple((self.name(x.children[0]), self.expr(x.children[1])) for x in args)))
        if k == 'conditional':
            return Node('if', tuple(self.expr(x) for x in c))
        if k in {'or_expr', 'and_expr'}:
            result = self.expr(c[0])
            for x in c[1:]:
                result = Node(k[:-5], (result, self.expr(x)))
            return result
        if k in {'logical_not', 'negate', 'positive'}:
            return Node('unary', (k, self.expr(c[0])))
        if k in {'sum_expr', 'product', 'comparison'}:
            result = self.expr(c[0])
            for i in range(1, len(c), 2):
                result = Node('binary', (self.name(c[i]), result, self.expr(c[i + 1])))
            return result
        if k == 'postfix':
            result = self.expr(c[0])
            for projection in c[1:]:
                if getattr(projection, 'type', None) == 'QMARK':
                    result = Node('propagate', (result,))
                else:
                    result = Node('project', (result, str(projection.children[0])))
            return result
        if k == 'take_block':
            stages = tuple(self.expr(x.children[0]) for x in c[1:-1])
            return Node('take', (self.expr(c[0]), stages, self.expr(c[-1])))
        if k == 'match_block':
            arms = []
            for arm in c[1:]:
                ac = self.children(arm)
                if self.kind(arm) == 'otherwise_arm':
                    arms.append((Node('anything'), None, self.suite(ac[0])))
                else:
                    arms.append((self.pattern(ac[0]), self.expr(ac[1]) if len(ac) == 3 else None, self.suite(ac[-1])))
            return Node('match', (self.expr(c[0]), tuple(arms)))
        if k == 'repeat_block':
            return Node('repeat', (str(c[0]), self.expr(c[1]), self.suite(c[2])))
        if k == 'extract_first':
            return Node('primitive', ('extract first', (('from', self.expr(c[0])),)))
        if k == 'extract_item':
            return Node('primitive', ('extract item', (('at', self.expr(c[0])), ('from', self.expr(c[1])))))
        raise OracleError('unsupported expression ' + str(k))


class Machine:
    """Explicit continuation machine with function and loop boundaries."""
    def __init__(self, reader: Reader, steps: int = 10_000_000, frames: int = 4096):
        self.reader = reader
        self.steps_limit = steps
        self.frames_limit = frames
        self.steps = 0
        self.frames = 0
        self.maximum_frames = 0
        self.values: List[Any] = []
        self.tasks: List[Tuple[Any, ...]] = []
        self.globals: Dict[str, Any] = dict(reader.functions)

    def lookup(self, name: str, env: Dict[str, Any]) -> Any:
        if name in env:
            return env[name]
        if name in self.globals:
            return self.globals[name]
        raise OracleError('unbound name ' + name)

    def construct(self, name: str, value: Any, supplied: bool) -> VariantValue:
        if name in {'present', 'perfect', 'imperfect'}:
            if not supplied:
                raise OracleError('missing constructor payload ' + name)
            return {'present': present, 'perfect': perfect, 'imperfect': imperfect}[name](value)
        if name in self.reader.ambiguous:
            raise OracleError('ambiguous constructor ' + name)
        descriptor = self.reader.cases.get(name)
        if descriptor is None:
            raise OracleError('unknown constructor ' + name)
        owner, case, needs = descriptor
        if needs != supplied:
            raise OracleError('constructor arity ' + name)
        return VariantValue(owner, case, value, supplied)

    def project(self, value: Any, name: str) -> Any:
        if isinstance(value, RecordValue):
            for field_name, child in value.fields:
                if field_name == name:
                    return child
        elif isinstance(value, PairValue) and name in {'left', 'right'}:
            return getattr(value, name)
        elif isinstance(value, Ordinal) and name == 'value' and value.kind != 'Nat':
            return Ordinal('Nat', value.value)
        raise OracleError('unknown field ' + name)

    def pattern(self, value: Any, pattern: Node) -> Optional[Dict[str, Any]]:
        op, a = pattern.op, pattern.args
        if op == 'anything':
            return {}
        if op == 'literal':
            return {} if structural_equal(value, a[0]) else None
        if op == 'empty':
            return {} if isinstance(value, ListValue) and not len(value) else None
        if op == 'cons':
            return {a[0]: value.head(), a[1]: value.tail()} if isinstance(value, ListValue) and len(value) else None
        if op == 'pair':
            return {a[0]: value.left, a[1]: value.right} if isinstance(value, PairValue) else None
        if op == 'fields':
            if not isinstance(value, (RecordValue, PairValue)):
                return None
            return {local: self.project(value, name) for name, local in a[0]}
        if op == 'case':
            name, binding = a
            if not isinstance(value, VariantValue):
                return None
            if name in {'absent', 'present', 'perfect', 'imperfect'}:
                owner = 'Option' if name in {'absent', 'present'} else 'Outcome'
                matched = value.owner == owner and value.case == name
            else:
                if name in self.reader.ambiguous:
                    raise OracleError('ambiguous pattern constructor ' + name)
                descriptor = self.reader.cases.get(name)
                if descriptor is None:
                    raise OracleError('unknown pattern constructor ' + name)
                matched = (value.owner, value.case) == descriptor[:2]
            if not matched:
                return None
            if value.has_payload != (binding is not None):
                raise OracleError('pattern payload arity ' + name)
            return {} if binding is None else {binding: value.payload}
        raise OracleError('unsupported pattern ' + op)

    @staticmethod
    def boolean(value: Any) -> bool:
        if type(value) is not bool:
            raise OracleError('condition requires Bool')
        return value

    def binary(self, op: str, a: Any, b: Any) -> Any:
        if op in {'is', '=='}:
            return structural_equal(a, b)
        if op in {'is not', '!='}:
            return not structural_equal(a, b)
        if op in {'<', '<=', '>', '>='}:
            if isinstance(a, VariantValue) and isinstance(b, VariantValue) and a.owner == b.owner:
                order = self.reader.enum_order.get(a.owner)
                if order is None:
                    raise OracleError('variant ordering requires payload-free cases')
                a, b = order.index(a.case), order.index(b.case)
            elif isinstance(a, Ordinal) and isinstance(b, Ordinal) and a.kind == b.kind:
                a, b = a.value, b.value
            if type(a) is not type(b) or type(a) not in {int, Fraction, str}:
                raise OracleError('incompatible ordered operands')
            return {'<': lambda: a < b, '<=': lambda: a <= b, '>': lambda: a > b, '>=': lambda: a >= b}[op]()
        if type(a) is not type(b) or type(a) not in {int, Fraction}:
            raise OracleError('arithmetic requires identical numeric types')
        if op in {'+', 'plus'}:
            return a + b
        if op in {'-', 'minus'}:
            return a - b
        if op in {'*', 'times'}:
            return a * b
        if op in {'/', 'divided by'}:
            return imperfect(VariantValue('ArithmeticIssue', 'DivisionByZero')) if b == 0 else perfect(Fraction(a) / Fraction(b))
        raise OracleError('unknown binary operation ' + op)

    def primitive(self, name: str, arguments: Dict[str, Any]) -> Any:
        def args(*labels):
            if set(arguments) != set(labels):
                raise OracleError('primitive labels for ' + name)
            return [arguments[x] for x in labels]
        if name == 'as number':
            value, = args('value'); return Fraction(value)
        if name == 'concatenate':
            a, b = args('left', 'right'); return a + b
        if name == 'as natural':
            value, = args('value'); return perfect(Ordinal('Nat', value)) if value >= 0 else imperfect(VariantValue('RangeIssue', 'Negative'))
        if name in {'index', 'position', 'as index', 'as position'}:
            value, = args('value')
            if not isinstance(value, Ordinal):
                raise OracleError('ordinal primitive requires checked ordinal')
            if name == 'index':
                return Ordinal('Index', value.value)
            if name == 'position':
                return perfect(Ordinal('Position', value.value)) if value.value > 0 else imperfect(VariantValue('RangeIssue', 'ZeroPosition'))
            return Ordinal('Index', value.value - 1) if name == 'as index' else Ordinal('Position', value.value + 1)
        if name == 'size':
            value, = args('of'); return Ordinal('Nat', len(value))
        if name == 'append':
            value, target = args('value', 'to'); return ListValue(tuple(target.items()) + (value,))
        if name == 'concatenate lists':
            a, b = args('left', 'right'); return ListValue(tuple(a.items()) + tuple(b.items()))
        if name in {'total', 'average', 'minimum', 'maximum'}:
            value, = args('in'); items = list(value.items())
            if name == 'total':
                return sum(items, Fraction(0) if items and isinstance(items[0], Fraction) else 0)
            if not items:
                return ABSENT
            if name == 'average':
                return present(sum((Fraction(x) for x in items), Fraction(0)) / len(items))
            best = items[0]
            for item in items[1:]:
                if self.binary('<' if name == 'minimum' else '>', item, best):
                    best = item
            return present(best)
        if name == 'extract first':
            value, = args('from'); return present(value.head()) if len(value) else ABSENT
        if name == 'extract item':
            index, value = args('at', 'from')
            if not isinstance(index, Ordinal) or index.kind != 'Index':
                raise OracleError('extraction requires Index')
            return present(value.storage[value.offset + index.value]) if index.value < len(value) else ABSENT
        raise OracleError('unsupported primitive ' + name)

    def gather(self, nodes: Sequence[Node], env: Dict[str, Any], done: Tuple[Any, ...]) -> None:
        self.tasks.append(('gather', tuple(nodes), 0, env, [], done))

    def invoke_primitive(self, name: str, arguments: Dict[str, Any]) -> None:
        if name in {'map outcomes', 'process sequentially'}:
            if set(arguments) != {'in', 'using'} or not isinstance(arguments['in'], ListValue):
                raise OracleError('mapping requires a List and labelled callback')
            callback = arguments['using']
            if not isinstance(callback, (FunctionValue, PrimitiveFunction)):
                raise OracleError('mapping requires a function value')
            self.tasks.append(('map_step', arguments['in'], callback, 0, []))
        else:
            self.values.append(self.primitive(name, arguments))

    def invoke(self, function: FunctionValue, arguments: Dict[str, Any], tail: bool) -> None:
        if isinstance(function, PrimitiveFunction):
            if set(arguments) != set(function.labels):
                raise OracleError('primitive function labels for ' + function.name)
            self.invoke_primitive(function.name, arguments)
            return
        if not isinstance(function, FunctionValue):
            raise OracleError('value is not callable')
        labels = [p[0] for p in function.parameters]
        if len(labels) != len(set(labels)) or set(arguments) != set(labels):
            raise OracleError('call labels for ' + function.name)
        base = len(self.values)
        if tail:
            while self.tasks:
                frame = self.tasks.pop()
                if frame[0] == 'function_end':
                    base = frame[1]
                    self.values[base:] = []
                    self.frames -= 1
                    break
            else:
                raise OracleError('tail call requires a function boundary')
        self.frames += 1
        self.maximum_frames = max(self.maximum_frames, self.frames)
        if self.frames > self.frames_limit:
            raise OracleLimit('function frame limit')
        local = dict(function.captures)
        local.pop('it', None)
        for label, name in function.parameters:
            local[name] = arguments[label]
        if len(function.parameters) == 1:
            local['it'] = arguments[function.parameters[0][0]]
        self.tasks.extend([('function_end', base), ('seq', function.body, 0, local)])

    def schedule_repeat(self, context: RepeatContext, state: Any) -> None:
        local = dict(context.env); local[context.name] = state
        self.tasks.extend([('repeat_end', context), ('seq', context.body, 0, local)])

    def schedule_for(self, context: ForContext) -> None:
        if context.index >= len(context.values):
            self.values.append(None)
            return
        local = dict(context.env)
        item = context.values.storage[context.values.offset + context.index]
        local[context.name] = item
        # For-each keeps the surrounding implicit subject (R018 names its binders).
        if context.ordinal:
            kind, name = context.ordinal
            local[name] = Ordinal(kind, context.index + (kind == 'Position'))
        self.tasks.extend([('for_end', context), ('seq', context.body, 0, local)])

    def tail_target(self, marker: str) -> bool:
        for frame in reversed(self.tasks):
            if frame[0] == marker:
                return bool(frame[2] if marker == 'yield_end' else frame[1].tail)
            if frame[0] == 'function_end':
                return False
            if marker == 'yield_end' and frame[0] in {'repeat_end', 'for_end'}:
                return False
        return False

    def transfer(self, kind: str, value: Any = None) -> None:
        wanted = {'return': 'function_end', 'yield': 'yield_end', 'next': 'repeat_end', 'finish': 'repeat_end', 'skip': 'for_end', 'stop': 'for_end'}[kind]
        while self.tasks:
            frame = self.tasks.pop()
            marker = frame[0]
            if marker == wanted:
                if kind == 'return':
                    self.values[frame[1]:] = []; self.values.append(value); self.frames -= 1
                elif kind == 'yield':
                    self.values[frame[1]:] = []; self.values.append(value)
                elif kind in {'next', 'finish'}:
                    context = frame[1]; self.values[context.base:] = []
                    if kind == 'next':
                        self.schedule_repeat(context, value)
                    else:
                        self.values.append(value)
                else:
                    context = frame[1]; self.values[context.base:] = []
                    if kind == 'skip':
                        context.index += 1; self.schedule_for(context)
                    else:
                        self.values.append(None)
                return
            if marker == 'function_end' or (kind == 'yield' and marker in {'repeat_end', 'for_end'}):
                raise OracleError(kind + ' crosses its lexical boundary')
        raise OracleError(kind + ' has no lexical destination')

    def select(self, value: Any, arms, index: int, env: Dict[str, Any], tail: bool) -> None:
        while index < len(arms):
            pattern, guard, body = arms[index]
            bindings = self.pattern(value, pattern)
            if bindings is None:
                index += 1; continue
            local = dict(env); local.update(bindings)
            if guard:
                self.tasks.extend([('guard_done', value, arms, index, env, local, tail), ('expr', guard, local, False)])
            else:
                self.tasks.extend([('yield_end', len(self.values), tail), ('seq', body, 0, local)])
            return
        raise OracleError('nonexhaustive match during execution')

    def extension(self, frame: Tuple[Any, ...]) -> bool:
        """Handle an additional language continuation in a derived oracle."""
        return False

    def evaluate(self, entry: str = 'main') -> Any:
        # Constants are initialized in their source order in oracle test modules.
        if self.reader.constants:
            self.tasks.extend([('entry', entry), ('seq', tuple(self.reader.constants), 0, self.globals)])
        else:
            self.tasks.append(('entry', entry))
        while self.tasks:
            self.steps += 1
            if self.steps > self.steps_limit:
                raise OracleLimit('execution step limit')
            frame = self.tasks.pop(); op = frame[0]
            if self.extension(frame):
                continue
            if op == 'entry':
                self.invoke(self.lookup(frame[1], {}), {}, False)
            elif op == 'function_end':
                raise OracleError('function reached its end without return')
            elif op == 'yield_end':
                raise OracleError('value block reached its end without yield')
            elif op == 'repeat_end':
                raise OracleError('repeat body reached its end without next or finish')
            elif op == 'for_end':
                context = frame[1]; context.index += 1; self.schedule_for(context)
            elif op == 'seq':
                _, nodes, i, env = frame
                if i < len(nodes):
                    self.tasks.extend([('seq', nodes, i + 1, env), ('stmt', nodes[i], env)])
            elif op == 'stmt':
                _, node, env = frame; k, a = node.op, node.args
                if k == 'let':
                    self.tasks.extend([('bind', a[0], env), ('expr', a[1], env, False)])
                elif k in {'return', 'yield', 'next', 'finish'}:
                    tail = k == 'return' or (k in {'yield', 'finish'} and self.tail_target('yield_end' if k == 'yield' else 'repeat_end'))
                    self.tasks.extend([('transfer', k), ('expr', a[0], env, tail)])
                elif k in {'skip', 'stop'}:
                    self.transfer(k)
                elif k == 'perform':
                    self.tasks.extend([('discard',), ('expr', a[0], env, False)])
                elif k == 'for':
                    self.tasks.extend([('discard',), ('for_begin', a[0], a[1], a[3], env), ('expr', a[2], env, False)])
                else:
                    raise OracleError('unknown statement operation ' + k)
            elif op == 'bind':
                frame[2][frame[1]] = self.values.pop()
            elif op == 'discard':
                if self.values.pop() is not None:
                    raise OracleError('perform requires Unit')
            elif op == 'transfer':
                self.transfer(frame[1], self.values.pop())
            elif op == 'for_begin':
                value = self.values.pop()
                if not isinstance(value, ListValue):
                    raise OracleError('for each requires List')
                self.schedule_for(ForContext(frame[1], frame[2], value, frame[3], dict(frame[4]), len(self.values)))
            elif op == 'repeat_begin':
                state = self.values.pop()
                self.schedule_repeat(RepeatContext(frame[1], frame[2], dict(frame[3]), frame[4], len(self.values)), state)
            elif op == 'expr':
                _, node, env, tail = frame; k, a = node.op, node.args
                if k == 'const': self.values.append(a[0])
                elif k == 'name': self.values.append(self.lookup(a[0], env))
                elif k == 'reference':
                    if a[0] in env or a[0] in self.globals: self.values.append(self.lookup(a[0], env))
                    elif a[0] in PRIMITIVE_LABELS: self.values.append(PrimitiveFunction(a[0], PRIMITIVE_LABELS[a[0]]))
                    else: raise OracleError('unknown function reference ' + a[0])
                elif k == 'lambda':
                    captures = dict(env); captures.pop('it', None); fun = a[0]
                    self.values.append(FunctionValue(fun.name, fun.parameters, fun.body, captures))
                elif k == 'construct':
                    if a[1] is None: self.values.append(self.construct(a[0], None, False))
                    else: self.tasks.extend([('construct_done', a[0]), ('expr', a[1], env, False)])
                elif k == 'record':
                    self.gather([x[1] for x in a[1]], env, ('record_done', a[0], tuple(x[0] for x in a[1])))
                elif k == 'list': self.gather(a[0], env, ('list_done',))
                elif k == 'pair': self.gather(a, env, ('pair_done',))
                elif k == 'project': self.tasks.extend([('project_done', a[1]), ('expr', a[0], env, False)])
                elif k in {'call', 'primitive'}:
                    target = None if k == 'primitive' else env.get(a[0], self.globals.get(a[0]))
                    self.gather([x[1] for x in a[1]], env, ('call_done', a[0], tuple(x[0] for x in a[1]), target, tail))
                elif k == 'unary': self.tasks.extend([('unary_done', a[0]), ('expr', a[1], env, False)])
                elif k == 'binary': self.gather(a[1:], env, ('binary_done', a[0]))
                elif k == 'if': self.tasks.extend([('condition_done', a[1], a[2], env, tail), ('expr', a[0], env, False)])
                elif k in {'and', 'or'}: self.tasks.extend([('short_done', k, a[1], env), ('expr', a[0], env, False)])
                elif k == 'propagate': self.tasks.extend([('propagate_done',), ('expr', a[0], env, False)])
                elif k == 'match': self.tasks.extend([('match_done', a[1], env, tail), ('expr', a[0], env, False)])
                elif k == 'take':
                    self.tasks.extend([('yield_end', len(self.values), tail), ('take_step', a[1], a[2], env, 0, tail), ('expr', a[0], env, False)])
                elif k == 'repeat': self.tasks.extend([('repeat_begin', a[0], a[2], env, tail), ('expr', a[1], env, False)])
                else: raise OracleError('unknown expression operation ' + k)
            elif op == 'gather':
                _, nodes, i, env, collected, done = frame
                if i < len(nodes):
                    self.tasks.extend([('gather_one', nodes, i, env, collected, done), ('expr', nodes[i], env, False)])
                else:
                    self.values.append(collected); self.tasks.append(done)
            elif op == 'gather_one':
                _, nodes, i, env, collected, done = frame
                collected.append(self.values.pop()); self.tasks.append(('gather', nodes, i + 1, env, collected, done))
            elif op == 'construct_done': self.values.append(self.construct(frame[1], self.values.pop(), True))
            elif op == 'record_done':
                values = self.values.pop(); name = frame[1]; supplied = dict(zip(frame[2], values))
                seen = set()
                while name in self.reader.aliases:
                    if name in seen: raise OracleError('cyclic record alias')
                    seen.add(name); name = self.reader.aliases[name]
                fields = self.reader.records.get(name)
                if fields is None or set(supplied) != set(fields) or len(frame[2]) != len(set(frame[2])):
                    raise OracleError('record field set for ' + name)
                self.values.append(RecordValue(name, tuple((f, supplied[f]) for f in fields)))
            elif op == 'list_done': self.values.append(ListValue(tuple(self.values.pop())))
            elif op == 'pair_done':
                values = self.values.pop(); self.values.append(PairValue(*values))
            elif op == 'project_done': self.values.append(self.project(self.values.pop(), frame[1]))
            elif op == 'call_done':
                values = self.values.pop(); _, name, labels, target, tail = frame
                if len(labels) != len(set(labels)): raise OracleError('duplicate call label')
                arguments = dict(zip(labels, values))
                if target is None: self.invoke_primitive(name, arguments)
                else: self.invoke(target, arguments, tail)
            elif op == 'map_step':
                _, items, callback, index, collected = frame
                if index == len(items):
                    self.values.append(ListValue(tuple(collected)))
                else:
                    self.tasks.append(('map_collect', items, callback, index, collected))
                    self.invoke(callback, {'item': items.storage[items.offset + index]}, False)
            elif op == 'map_collect':
                _, items, callback, index, collected = frame
                value = self.values.pop()
                if not isinstance(value, VariantValue) or value.owner != 'Outcome':
                    raise OracleError('outcome mapping callback returned a plain value')
                collected.append(value)
                self.tasks.append(('map_step', items, callback, index + 1, collected))
            elif op == 'unary_done':
                value = self.values.pop()
                self.values.append(not self.boolean(value) if frame[1] == 'logical_not' else -value if frame[1] == 'negate' else value)
            elif op == 'binary_done':
                a, b = self.values.pop(); self.values.append(self.binary(frame[1], a, b))
            elif op == 'condition_done':
                condition = self.boolean(self.values.pop()); self.tasks.append(('expr', frame[1] if condition else frame[2], frame[3], frame[4]))
            elif op == 'short_done':
                value = self.boolean(self.values.pop())
                if value == (frame[1] == 'or'): self.values.append(value)
                else: self.tasks.extend([('bool_done',), ('expr', frame[2], frame[3], False)])
            elif op == 'bool_done': self.values.append(self.boolean(self.values.pop()))
            elif op == 'propagate_done':
                value = self.values.pop()
                if not isinstance(value, VariantValue) or value.owner != 'Outcome': raise OracleError('propagation requires Outcome')
                if value.case == 'perfect': self.values.append(value.payload)
                else: self.transfer('return', value)
            elif op == 'match_done': self.select(self.values.pop(), frame[1], 0, frame[2], frame[3])
            elif op == 'guard_done':
                _, value, arms, index, env, local, tail = frame
                if self.boolean(self.values.pop()): self.tasks.extend([('yield_end', len(self.values), tail), ('seq', arms[index][2], 0, local)])
                else: self.select(value, arms, index + 1, env, tail)
            elif op == 'take_step':
                _, stages, final, env, i, tail = frame
                current = self.values.pop(); local = dict(env); local['it'] = current
                if i < len(stages): self.tasks.extend([('take_step', stages, final, env, i + 1, tail), ('expr', stages[i], local, False)])
                else: self.tasks.extend([('transfer', 'yield'), ('expr', final, local, tail)])
            else:
                raise OracleError('unknown continuation ' + str(op))
        if len(self.values) != 1 or self.frames != 0:
            raise OracleError('unbalanced evaluator completion')
        return self.values[0]


def run_source(source: str, *, steps: int = 10_000_000, frames: int = 4096) -> Tuple[Any, Machine]:
    machine = Machine(Reader(source), steps=steps, frames=frames)
    return machine.evaluate(), machine


def output(source: str, *, steps: int = 10_000_000, frames: int = 4096) -> str:
    return render(run_source(source, steps=steps, frames=frames)[0])


if __name__ == '__main__':
    if len(sys.argv) != 2:
        raise SystemExit('usage: functional_oracle.py SOURCE.rava')
    print(output(Path(sys.argv[1]).read_text()), end='')
