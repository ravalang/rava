#!/usr/bin/env python3
"""Independent canonical-source execution for M03 rules and collections."""
from __future__ import annotations
from dataclasses import dataclass
from fractions import Fraction
from functools import cmp_to_key
import hashlib
from pathlib import Path
import re
import sys
from typing import Any, Dict, Iterable, List, Optional, Tuple
import functional_oracle as core
import narrative_tree_oracle as tree_oracle
from functional_oracle import (ABSENT, FunctionValue, ListValue, Node, OracleError,
    OracleLimit, Ordinal, PairValue, PrimitiveFunction, RecordValue, VariantValue,
    imperfect, perfect, present, structural_equal)


class TextValue(str):
    """Human-facing text keeps a distinct value type in the oracle."""


@dataclass(frozen=True, eq=False)
class SetValue:
    elements: Tuple[Any, ...]

    def __len__(self) -> int:
        return len(self.elements)

    def items(self) -> Iterable[Any]:
        return iter(self.elements)

    def __eq__(self, other: Any) -> bool:
        return isinstance(other, SetValue) and len(self) == len(other) and all(
            any(structural_equal(value, match) for match in other.elements)
            for value in self.elements)


@dataclass(frozen=True, eq=False)
class DictionaryValue:
    entries: Tuple[PairValue, ...]

    def __len__(self) -> int:
        return len(self.entries)

    def __eq__(self, other: Any) -> bool:
        return isinstance(other, DictionaryValue) and len(self) == len(other) and all(
            any(structural_equal(entry.left, match.left) and
                structural_equal(entry.right, match.right) for match in other.entries)
            for entry in self.entries)


@dataclass(frozen=True)
class ValidatedValue:
    value: Any
    rule: str
    fingerprint: str


@dataclass(frozen=True)
class SelectorValue:
    steps: Tuple[Tuple[str, Optional[int]], ...]


@dataclass(frozen=True)
class FiniteDecimal:
    value: Fraction


COMPARISONS = {
    'at least': lambda a, b: a >= b,
    'at most': lambda a, b: a <= b,
    'exactly': lambda a, b: a == b,
    'more than': lambda a, b: a > b,
    'fewer than': lambda a, b: a < b,
}
PRIMITIVES = {
    **tree_oracle.PRIMITIVES,
    'plain text': ('from',),
    'unique values': ('in',), 'ordered values': ('in',),
    'ordered entries': ('in',), 'checked dictionary': ('in',),
    'combined sets': ('left', 'right'), 'shared values': ('left', 'right'),
    'excluding values': ('from', 'in'), 'contains': ('value', 'in'),
    'combine assessments': ('first', 'second'), 'compile selector': ('source',),
    'select nodes': ('in', 'using'), 'select one': ('in', 'using'),
    'replace one': ('in', 'using', 'with'), 'finite decimal': ('value',),
}


def unique(values: Iterable[Any]) -> SetValue:
    result: List[Any] = []
    for value in values:
        if not any(structural_equal(value, old) for old in result):
            result.append(value)
    return SetValue(tuple(result))


def dictionary(values: Iterable[PairValue], checked: bool = False) -> Any:
    result: List[PairValue] = []
    for pair in values:
        if not isinstance(pair, PairValue):
            raise OracleError('Dictionary entries require pairs')
        index = next((i for i, old in enumerate(result)
                      if structural_equal(pair.left, old.left)), None)
        if index is None:
            result.append(pair)
        elif checked:
            return imperfect(RecordValue('DuplicateKey', (('key', pair.left),)))
        else:
            result[index] = pair
    value = DictionaryValue(tuple(result))
    return perfect(value) if checked else value


class Reader(core.Reader):
    def _load(self) -> None:
        self.rules: Dict[str, FunctionValue] = {}
        self.rule_types: Dict[str, str] = {}
        self.rule_sources: Dict[str, str] = {}
        self.nouns: Dict[str, str] = {}
        self.members: Dict[Tuple[str, str], str] = {}
        custom = []
        ordinary = []
        original = list(self.tree.children)
        for node in original:
            actual = self.children(node)[0] if self.kind(node) == 'public_decl' else node
            if self.kind(actual) in {'rule_decl', 'noun_decl', 'members_decl', 'sentence_rule'}:
                custom.append(actual)
            else:
                ordinary.append(node)
        self.tree.children = ordinary
        try:
            super()._load()
        finally:
            self.tree.children = original
        for node in custom:
            kind, children = self.kind(node), self.children(node)
            if kind == 'noun_decl':
                noun, target = str(children[0]), self.name(children[1])
                if noun in self.nouns:
                    raise OracleError('duplicate noun '+noun)
                self.nouns[noun] = target
            elif kind == 'members_decl':
                phrase, target, selector = (self.name(child) for child in children)
                if (target, phrase) in self.members:
                    raise OracleError('duplicate members '+phrase)
                self.members[target, phrase] = selector
        # Rules first, so that a sentence may be qualified by a rule declared after it.
        for node in sorted(custom, key=lambda node: self.kind(node) != 'rule_decl'):
            kind, children = self.kind(node), self.children(node)
            if kind == 'rule_decl':
                name = self.name(children[0])
                target = self.name(children[1])
                predicate = self.expr(children[2])
            elif kind == 'sentence_rule':
                name, target, predicate = self.sentence(children)
            else:
                continue
            if name in self.rules:
                raise OracleError('duplicate rule '+name)
            self.rule_types[name] = target
            self.rule_sources[name] = self.text(node)
            self.rules[name] = FunctionValue('rule '+name, (('value', '__subject'),),
                (Node('return', (predicate,)),))
        self.cases['AssessmentIssue.DifferentSubjects'] = ('AssessmentIssue', 'DifferentSubjects', False)
        self.cases['JsonIssue.NonTerminatingNumber'] = ('JsonIssue', 'NonTerminatingNumber', False)
        tree_oracle.register(self)

    def sentence(self, children: List[Any]) -> Tuple[str, str, Node]:
        """A sentence's rule name, subject type and predicate over `it`: the words after the
        bound are a members phrase, or the longest members phrase that ends them preceded by
        the name of a rule over its elements."""
        name = self.name(children[0])
        target = self.nouns.get(name.split()[-1])
        words = self.name(children[2]).split()
        readings = [(' '.join(words[:cut]), self.members[target, ' '.join(words[cut:])])
                    for cut in range(len(words)) if (target, ' '.join(words[cut:])) in self.members]
        if target is None or not readings:
            raise OracleError('missing narrative vocabulary for '+name)
        qualifier, selector = readings[0]
        if qualifier and qualifier not in self.rules:
            raise OracleError('unknown qualifier '+qualifier)
        function = self.functions.get(selector)
        if function is None or len(function.parameters) != 1:
            raise OracleError('members selector must be unary')
        source = Node('call', (selector, ((function.parameters[0][0], Node('name', ('it',))),)))
        satisfied = (Node('rule-use', ('satisfies', qualifier, Node('name', ('__member',))))
                     if qualifier else Node('const', (True,)))
        bound = self.children(children[1])
        spelled = self.name(children[1])
        if not bound:
            if spelled == 'only' and not qualifier:
                raise OracleError('only needs a qualifier')
            kind = 'all' if spelled == 'only' else 'none'
            if not qualifier:
                satisfied = Node('const', (True,))
            return name, target, Node('quantify', (kind, '', None, source, '__member', satisfied))
        if getattr(bound[1], 'type', None) == 'PERCENT':
            if not qualifier:
                raise OracleError('a percentage needs a qualifier')
            threshold = Node('const', (Fraction(str(bound[1])[:-1])/100,))
            return name, target, Node('quantify', ('percent', self.name(bound[0]), threshold,
                source, '__member', satisfied))
        return name, target, Node('quantify', ('count', self.name(bound[0]), self.expr(bound[1]),
            source, '__member', satisfied))

    def expr(self, tree: Any) -> Node:
        kind = self.kind(tree)
        if kind is None:
            if getattr(tree, 'type', None) == 'TEXT':
                return Node('const', (TextValue(core.decode_string(str(tree)[4:])),))
            return super().expr(tree)
        children = self.children(tree)
        if kind in {'satisfies', 'must_satisfy', 'should_satisfy'}:
            return Node('rule-use', (kind, self.name(children[1]), self.expr(children[0])))
        if kind == 'set_literal':
            return Node('set', (self.expr(children[1]),))
        if kind == 'dictionary_literal':
            pairs = tuple(Node('pair', (self.expr(pair.children[0]), self.expr(pair.children[1])))
                          for pair in children[2:])
            return Node('dictionary', (pairs,))
        if kind == 'universal_quantifier':
            return Node('quantify', (self.name(children[0]), '', None,
                self.expr(children[1]), str(children[2]), self.expr(children[3])))
        if kind == 'most_quantifier':
            return Node('quantify', ('percent', 'more than', Node('const', (Fraction(1, 2),)),
                self.expr(children[0]), str(children[1]), self.expr(children[2])))
        if kind in {'counted_quantifier', 'proportion_quantifier'}:
            threshold = Node('const', (Fraction(str(children[1])[:-1])/100,)) if kind == 'proportion_quantifier' else self.expr(children[1])
            return Node('quantify', ('percent' if kind == 'proportion_quantifier' else 'count',
                self.name(children[0]), threshold, self.expr(children[2]), str(children[3]), self.expr(children[4])))
        if kind == 'query_block':
            source, row = self.expr(children[0]), str(children[1])
            stages = tuple(self.stage(stage) for stage in children[2:] if self.kind(stage) != 'parallel')
            return Node('query', (source, row, stages))
        if kind == 'extract_value':
            return Node('primitive', ('extract value', (('for', self.expr(children[0])), ('from', self.expr(children[1])))))
        if kind == 'extract_path':
            return Node('path', (core.decode_string(str(children[0])), self.expr(children[1])))
        return super().expr(tree)

    def stage(self, tree: Any) -> Tuple[Any, ...]:
        kind, children = self.kind(tree), self.children(tree)
        if kind in {'filter_stage', 'unique_stage', 'take_stage_query'}:
            return (kind.split('_')[0], self.expr(children[0]))
        if kind in {'map_stage', 'group_stage'}:
            return (kind.split('_')[0], self.expr(children[0]), str(children[1]))
        if kind == 'sort_stage':
            return ('sort', self.expr(children[0]), self.name(children[1]) == 'descending')
        if kind in {'join_stage', 'left_join_stage'}:
            return ('join', self.expr(children[0]), str(children[1]),
                    self.expr(children[2]), str(children[3]), kind == 'left_join_stage')
        if kind == 'count_stage':
            return ('count',)
        if kind == 'aggregate_stage':
            return ('aggregate', self.name(children[0]), self.expr(children[1]))
        raise OracleError('unknown query stage '+str(kind))


class Machine(core.Machine):
    def __init__(self, reader: Reader, steps: int = 10_000_000, frames: int = 4096,
                 items: int = 100_000):
        super().__init__(reader, steps, frames)
        self.item_limit = items
        self.callback_evaluations = 0

    def bounded(self, values: Iterable[Any]) -> ListValue:
        result = []
        for value in values:
            if len(result) >= self.item_limit:
                raise OracleLimit('collection item limit')
            result.append(value)
        return ListValue(tuple(result))

    def project(self, value: Any, name: str) -> Any:
        if isinstance(value, FiniteDecimal) and name == 'value':
            return value.value
        if isinstance(value, tree_oracle.ValidatedTreeValue) and name in {'value','schema_name','schema_version'}:
            return getattr(value,name)
        if isinstance(value, ValidatedValue) and name == 'value':
            return value.value
        return super().project(value, name)

    def compare(self, left: Any, right: Any) -> int:
        if structural_equal(left, right):
            return 0
        return -1 if self.binary('<', left, right) else 1

    def primitive(self, name: str, arguments: Dict[str, Any]) -> Any:
        tree_result=tree_oracle.primitive(self,name,arguments)
        if tree_result is not NotImplemented:return tree_result
        def args(*labels: str):
            if set(arguments) != set(labels):
                raise OracleError('primitive labels for '+name)
            return [arguments[label] for label in labels]
        if name == 'plain text':
            value, = args('from')
            if not isinstance(value, TextValue):raise OracleError('plain text requires Text')
            return str(value)
        if name == 'unique values':
            values, = args('in'); return unique(values.items())
        if name == 'ordered values':
            values, = args('in')
            if not isinstance(values, SetValue):
                raise OracleError('ordered values requires Set')
            return self.bounded(sorted(values.elements, key=cmp_to_key(self.compare)))
        if name == 'ordered entries':
            values, = args('in')
            if not isinstance(values, DictionaryValue):
                raise OracleError('ordered entries requires Dictionary')
            return self.bounded(sorted(values.entries, key=cmp_to_key(lambda a, b: self.compare(a.left, b.left))))
        if name == 'checked dictionary':
            values, = args('in'); return dictionary(values.items(), checked=True)
        if name == 'contains':
            value, values = args('value', 'in')
            if not isinstance(values, SetValue):
                raise OracleError('contains requires Set')
            return any(structural_equal(value, other) for other in values.items())
        if name in {'combined sets', 'shared values', 'excluding values'}:
            left, right = args('from', 'in') if name == 'excluding values' else args('left', 'right')
            if not isinstance(left, SetValue) or not isinstance(right, SetValue):
                raise OracleError('set operation requires Sets')
            if name == 'combined sets':
                return unique((*left.elements, *right.elements))
            return SetValue(tuple(value for value in left.elements
                if any(structural_equal(value, other) for other in right.elements) == (name == 'shared values')))
        if name == 'extract value':
            key, values = args('for', 'from')
            if not isinstance(values, DictionaryValue):
                raise OracleError('key extraction requires Dictionary')
            return next((present(pair.right) for pair in values.entries
                         if structural_equal(pair.left, key)), ABSENT)
        if name == 'combine assessments':
            first, second = args('first', 'second')
            a, b = self.project(first, 'value'), self.project(second, 'value')
            if not structural_equal(a, b):
                return imperfect(VariantValue('AssessmentIssue', 'DifferentSubjects'))
            concerns = self.bounded((*self.project(first, 'concerns').items(),
                                     *self.project(second, 'concerns').items()))
            return perfect(RecordValue('Assessment', (('value', a), ('concerns', concerns))))
        if name == 'finite decimal':
            value, = args('value')
            denominator = Fraction(value).denominator
            for factor in (2, 5):
                while denominator % factor == 0:
                    denominator //= factor
            return perfect(FiniteDecimal(Fraction(value))) if denominator == 1 else imperfect(VariantValue('JsonIssue', 'NonTerminatingNumber'))
        return super().primitive(name, arguments)

    def invoke_primitive(self,name: str,arguments: Dict[str,Any]) -> None:
        if not tree_oracle.dispatch(self,name,arguments):
            super().invoke_primitive(name,arguments)

    def natural(self, value: Any) -> int:
        if isinstance(value, Ordinal) and value.kind == 'Nat':
            return value.value
        if type(value) is int and value >= 0:
            return value
        raise OracleError('count requires a non-negative integral value')

    def callback(self, expression: Node, env: Dict[str, Any], row: str, value: Any) -> None:
        local = dict(env); local[row] = value; local['it'] = value
        self.callback_evaluations += 1
        self.tasks.append(('expr', expression, local, False))

    def extension(self, frame: Tuple[Any, ...]) -> bool:
        if tree_oracle.extension(self,frame):return True
        op = frame[0]
        if op == 'expr':
            _, node, env, tail = frame
            kind, args = node.op, node.args
            if kind == 'reference' and args[0] in PRIMITIVES:
                self.values.append(PrimitiveFunction(args[0], PRIMITIVES[args[0]]))
            elif kind == 'set':
                self.tasks.extend([('m03-set-done',), ('expr', args[0], env, False)])
            elif kind == 'dictionary':
                self.gather(args[0], env, ('m03-dictionary-done',))
            elif kind == 'rule-use':
                self.tasks.extend([('m03-rule-begin', args[0], args[1]), ('expr', args[2], env, False)])
            elif kind == 'path':
                self.tasks.extend([('m03-path-done', args[0]), ('expr', args[1], env, False)])
            elif kind == 'quantify':
                quantifier, bound, threshold, source, binder, predicate = args
                self.gather(([threshold] if threshold else [])+[source], env,
                    ('m03-quantifier-begin', quantifier, bound, binder, predicate, env))
            elif kind == 'query':
                self.tasks.extend([('m03-query-begin', args[1], args[2], env), ('expr', args[0], env, False)])
            else:
                return False
        elif op == 'm03-set-done':
            value = self.values.pop()
            if not isinstance(value, ListValue):
                raise OracleError('Set literal requires List values')
            self.values.append(unique(value.items()))
        elif op == 'm03-dictionary-done':
            self.values.append(dictionary(self.values.pop()))
        elif op == 'm03-rule-begin':
            subject = self.values.pop()
            rule = self.reader.rules.get(frame[2])
            if rule is None:
                raise OracleError('unknown rule '+frame[2])
            self.tasks.append(('m03-rule-done', frame[1], frame[2], subject))
            self.invoke(rule, {'value': subject}, False)
        elif op == 'm03-rule-done':
            verdict = self.boolean(self.values.pop()); mode, name, subject = frame[1:]
            fingerprint = hashlib.sha256(self.reader.rule_sources[name].encode()).hexdigest()
            explanation = TextValue('Rule '+name+' was not satisfied')
            if mode == 'satisfies':
                result = verdict
            elif mode == 'must_satisfy':
                result = perfect(ValidatedValue(subject, name, fingerprint)) if verdict else imperfect(
                    RecordValue('RuleViolation', (('subject', subject), ('rule_name', name),
                        ('rule_fingerprint', fingerprint), ('explanation', explanation))))
            else:
                concerns = () if verdict else (RecordValue('Concern', (('rule_name', name),
                    ('rule_fingerprint', fingerprint), ('explanation', explanation))),)
                result = RecordValue('Assessment', (('value', subject), ('concerns', ListValue(concerns))))
            self.values.append(result)
        elif op == 'm03-path-done':
            current = self.values.pop()
            absent = False
            for field in frame[1].split('.'):
                while isinstance(current, VariantValue) and current.owner == 'Option':
                    if current.case == 'absent':
                        absent = True; break
                    current = current.payload
                if absent:
                    break
                current = self.project(current, field)
            while not absent and isinstance(current, VariantValue) and current.owner == 'Option':
                if current.case == 'absent':
                    absent = True
                else:
                    current = current.payload
            self.values.append(ABSENT if absent else present(current))
        elif op == 'm03-quantifier-begin':
            _, kind, bound, binder, predicate, env = frame
            gathered = self.values.pop(); population = gathered[-1]
            if not isinstance(population, (ListValue, SetValue)):
                raise OracleError('quantification requires List or Set')
            threshold = gathered[0] if len(gathered) == 2 else None
            if kind == 'count':
                threshold = self.natural(threshold)
            elif kind == 'percent' and not Fraction(0) <= threshold <= Fraction(1):
                raise OracleError('percentage outside 0..100')
            values = tuple(population.items())
            self.tasks.append(('m03-quantifier-step', kind, bound, threshold, values,
                binder, predicate, env, isinstance(population, SetValue), 0, 0))
        elif op == 'm03-quantifier-step':
            _, kind, bound, threshold, values, binder, predicate, env, unordered, index, count = frame
            if index == len(values):
                if kind == 'all': result = count == len(values)
                elif kind == 'any': result = count > 0
                elif kind == 'none': result = count == 0
                elif kind == 'count': result = COMPARISONS[bound](count, threshold)
                else: result = bool(values) and COMPARISONS[bound](threshold.denominator*count, threshold.numerator*len(values))
                self.values.append(result)
            else:
                self.tasks.append(('m03-quantifier-result', frame))
                self.callback(predicate, env, binder, values[index])
        elif op == 'm03-quantifier-result':
            prior = frame[1]
            _, kind, bound, threshold, values, binder, predicate, env, unordered, index, count = prior
            verdict = self.boolean(self.values.pop())
            if not unordered and ((kind == 'all' and not verdict) or (kind in {'any','none'} and verdict)):
                self.values.append(kind == 'any')
            else:
                self.tasks.append((*prior[:-2], index+1, count+verdict))
        elif op == 'm03-query-begin':
            source = self.values.pop()
            if not isinstance(source, ListValue):
                raise OracleError('query requires an ordered List')
            self.tasks.append(('m03-query-stage', source, frame[1], frame[2], 0, frame[3]))
        elif op == 'm03-query-stage':
            _, values, row, stages, index, env = frame
            if index == len(stages):
                self.values.append(values)
                return True
            stage = stages[index]; kind = stage[0]
            if kind in {'count', 'aggregate'} and index+1 != len(stages):
                raise OracleError('aggregation must end the query')
            if kind == 'count':
                self.values.append(Ordinal('Nat', len(values)))
            elif kind == 'take':
                self.tasks.extend([('m03-query-take', frame), ('expr', stage[1], env, False)])
            elif kind == 'join':
                self.tasks.extend([('m03-query-join-source', frame), ('expr', stage[1], env, False)])
            else:
                expression = stage[2] if kind == 'aggregate' else stage[1]
                self.tasks.append(('m03-query-map-row', frame, expression, 0, []))
        elif op == 'm03-query-take':
            state = frame[1]; _, values, row, stages, index, env = state
            count = self.natural(self.values.pop())
            self.tasks.append(('m03-query-stage', self.bounded(list(values.items())[:count]), row, stages, index+1, env))
        elif op == 'm03-query-map-row':
            _, state, expression, offset, calculated = frame
            _, values, row, stages, index, env = state
            if offset == len(values):
                self.finish_stage(state, calculated)
            else:
                self.tasks.append(('m03-query-map-result', state, expression, offset, calculated))
                self.callback(expression, env, row, values.storage[values.offset+offset])
        elif op == 'm03-query-map-result':
            _, state, expression, offset, calculated = frame
            calculated.append(self.values.pop())
            self.tasks.append(('m03-query-map-row', state, expression, offset+1, calculated))
        elif op == 'm03-query-join-source':
            right = self.values.pop()
            if not isinstance(right, ListValue):
                raise OracleError('join requires a List on its right')
            self.tasks.append(('m03-query-join-pair', frame[1], right, 0, 0, False, []))
        elif op == 'm03-query-join-pair':
            _, state, right, left_index, right_index, matched, results = frame
            _, left, row, stages, index, env = state; stage = stages[index]
            if left_index == len(left):
                next_env = dict(env); next_env.pop(row, None); next_env.pop(stage[2], None)
                self.tasks.append(('m03-query-stage', self.bounded(results), stage[4], stages, index+1, next_env))
            elif right_index == len(right):
                if stage[5] and not matched:
                    results.append(PairValue(left.storage[left.offset+left_index], ABSENT))
                self.tasks.append(('m03-query-join-pair', state, right, left_index+1, 0, False, results))
            else:
                self.tasks.append(('m03-query-join-result', frame))
                local = dict(env); local[stage[2]] = right.storage[right.offset+right_index]
                self.callback(stage[3], local, row, left.storage[left.offset+left_index])
        elif op == 'm03-query-join-result':
            previous = frame[1]
            _, state, right, left_index, right_index, matched, results = previous
            _, left, row, stages, index, env = state
            verdict = self.boolean(self.values.pop())
            if verdict:
                right_value = right.storage[right.offset+right_index]
                results.append(PairValue(left.storage[left.offset+left_index], present(right_value) if stages[index][5] else right_value))
                if len(results) > self.item_limit:
                    raise OracleLimit('join output item limit')
            self.tasks.append(('m03-query-join-pair', state, right, left_index, right_index+1, matched or verdict, results))
        else:
            return False
        return True

    def finish_stage(self, state: Tuple[Any, ...], calculated: List[Any]) -> None:
        _, source, row, stages, index, env = state
        stage = stages[index]; kind = stage[0]; values = list(source.items())
        if kind == 'filter':
            result = self.bounded(value for value, keep in zip(values, calculated) if self.boolean(keep))
        elif kind == 'map':
            result = self.bounded(calculated); row = stage[2]
        elif kind == 'unique':
            keys = []; result_values = []
            for value, key in zip(values, calculated):
                if not any(structural_equal(key, old) for old in keys):
                    keys.append(key); result_values.append(value)
            result = self.bounded(result_values)
        elif kind == 'sort':
            entries = list(zip(values, calculated))
            sign = -1 if stage[2] else 1
            entries.sort(key=cmp_to_key(lambda a, b: sign*self.compare(a[1], b[1])))
            result = self.bounded(value for value, _ in entries)
        elif kind == 'group':
            groups: List[Tuple[Any, List[Any]]] = []
            for value, key in zip(values, calculated):
                found = next((group for group in groups if structural_equal(group[0], key)), None)
                if found is None:
                    groups.append((key, [value]))
                else:
                    found[1].append(value)
            result = self.bounded(RecordValue('Group', (('key', key), ('items', self.bounded(items)))) for key, items in groups)
            row = stage[2]
        elif kind == 'aggregate':
            operation = stage[1]
            if operation == 'sum':
                result = sum(calculated, Fraction(0) if calculated and type(calculated[0]) is Fraction else 0)
            elif not calculated:
                result = ABSENT
            elif operation == 'average':
                result = present(sum((Fraction(value) for value in calculated), Fraction(0))/len(calculated))
            else:
                best = calculated[0]
                for value in calculated[1:]:
                    if self.compare(value, best) == (-1 if operation == 'minimum' else 1):
                        best = value
                result = present(best)
            self.values.append(result)
            return
        else:
            raise OracleError('unrecognized query stage '+kind)
        if kind in {'map', 'group'}:
            env = dict(env); env.pop(state[2], None)
        self.tasks.append(('m03-query-stage', result, row, stages, index+1, env))


def run_source(source: str, *, steps: int = 10_000_000, frames: int = 4096,
               items: int = 100_000) -> Tuple[Any, Machine]:
    machine = Machine(Reader(source), steps, frames, items)
    return machine.evaluate(), machine


def output(source: str, *, steps: int = 10_000_000, frames: int = 4096) -> str:
    return core.render(run_source(source, steps=steps, frames=frames)[0])


if __name__ == '__main__':
    if len(sys.argv) != 2:
        raise SystemExit('usage: narrative_oracle.py SOURCE.rava')
    print(output(Path(sys.argv[1]).read_text()), end='')
