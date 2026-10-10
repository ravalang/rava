"""Executable reference models for selected Rava 0.1 contracts.

The models use Python values and explicit type descriptions to exercise the
specification's algebraic invariants. Runtime and frontend conformance
requirements are documented in CONFORMANCE.md.
"""
from dataclasses import dataclass
from fractions import Fraction
from typing import Any, Callable, Iterable, Optional, Tuple
import html
import re

@dataclass(frozen=True)
class Outcome:
    tag: str
    payload: Any
    def __post_init__(self):
        if self.tag not in ('perfect', 'imperfect'):
            raise ValueError('invalid outcome constructor')
    def __bool__(self):
        raise TypeError('Outcome is not Bool')

def perfect(value): return Outcome('perfect', value)
def imperfect(reason): return Outcome('imperfect', reason)

@dataclass(frozen=True)
class Option:
    exists: bool
    value: Any = None
    def __bool__(self):
        raise TypeError('Option is not Bool')

def present(value): return Option(True, value)
ABSENT = Option(False)

@dataclass(frozen=True)
class Value:
    value: Any

@dataclass(frozen=True)
class Transfer:
    target: str
    kind: str
    payload: Any = None

def consume(result, target, kind):
    if isinstance(result, Transfer) and result.target == target and result.kind == kind:
        return Value(result.payload)
    return result

def pipeline(initial, stages, final):
    result = Value(initial)
    for stage in stages:
        if isinstance(result, Transfer):
            return result
        result = stage(result.value)
        if not isinstance(result, (Value, Transfer)):
            raise TypeError('A model stage must explicitly return Value or Transfer')
    return result if isinstance(result, Transfer) else final(result.value)

def propagation(result, target):
    if not isinstance(result, Outcome):
        raise TypeError('Propagation requires Outcome')
    return Value(result.payload) if result.tag == 'perfect' else Transfer(target, 'return', result)

def for_each(values, target, body):
    for index, value in enumerate(values):
        result = body(value, index)
        if isinstance(result, Transfer):
            if result.target != target:
                return result
            if result.kind == 'skip':
                continue
            if result.kind == 'stop':
                return Value(None)
            return result
        if not isinstance(result, Value) or result.value is not None:
            raise TypeError('For body must complete with Unit')
    return Value(None)

def repeat(initial, target, body, *, model_limit=10000):
    state = initial
    for _ in range(model_limit):
        result = body(state)
        if not isinstance(result, Transfer):
            raise TypeError('Repeat body cannot fall through')
        if result.target != target:
            return result
        if result.kind == 'next':
            if type(result.payload) is not type(initial):
                raise TypeError('Repeat state type changed')
            state = result.payload
        elif result.kind == 'finish':
            return Value(result.payload)
        else:
            return result
    raise RuntimeError('MODEL STEP LIMIT: not a Rava outcome or termination claim')

# Explicit type descriptions for selected static contract tests.
@dataclass(frozen=True)
class Type:
    name: str
    args: Tuple[Any, ...] = ()
INT = Type('Int'); NUMBER = Type('Number'); BOOL = Type('Bool')
STRING = Type('String'); UNIT = Type('Unit'); NEVER = Type('Never')
def out_type(t, e): return Type('Outcome', (t,e))
def list_type(t): return Type('List',(t,))
def option_type(t): return Type('Option',(t,))
def local_join(types):
    locals_ = [t for t in types if t != NEVER]
    if not locals_: return NEVER
    if any(t != locals_[0] for t in locals_):
        raise TypeError('incompatible local branch values')
    return locals_[0]

def check_propagation(value_type, function_type, *, boundary='function'):
    if boundary != 'function' or value_type.name != 'Outcome' or function_type.name != 'Outcome':
        raise TypeError('invalid propagation boundary or type')
    if value_type.args[1] != function_type.args[1]:
        raise TypeError('propagation reason type mismatch')
    return value_type.args[0]

def check_call(parameters, arguments):
    # arguments is an ordered sequence; using a dict would erase duplicate labels.
    labels=[label for label,_ in arguments]
    if len(labels)!=len(set(labels)) or set(labels)!=set(parameters):
        raise TypeError('duplicate, missing, or unknown argument label')
    for label,ty in arguments:
        if parameters[label] != ty:
            raise TypeError('argument type mismatch')
    return tuple(labels)

def effects_allowed(actual, declared):
    return set(actual) <= set(declared)

def check_closed_match(variants, arms):
    # arms are (constructor or '*', guarded); exact finite coverage model only.
    variants=set(variants); covered=set()
    for constructor,guarded in arms:
        remaining=variants-covered
        if not remaining or (constructor!='*' and constructor in covered):
            raise TypeError('unreachable arm')
        if constructor!='*' and constructor not in variants:
            raise TypeError('invalid constructor')
        if not guarded:
            covered |= remaining if constructor=='*' else {constructor}
    if covered != variants:
        raise TypeError('non-exhaustive match')
    return True

def require_bool(value):
    if type(value) is not bool: raise TypeError('expected Bool')
    return value

def quantify(kind, population, predicate, *, unordered=False):
    if kind not in ('all','any','none'): raise ValueError('unknown quantifier')
    if unordered:
        values=[require_bool(predicate(x)) for x in population]
        return all(values) if kind=='all' else any(values) if kind=='any' else not any(values)
    if kind=='all':
        for x in population:
            if not require_bool(predicate(x)): return False
        return True
    for x in population:
        if require_bool(predicate(x)): return kind=='any'
    return kind=='none'

_COMPARISONS={
    'at least': lambda a,b:a>=b,
    'at most': lambda a,b:a<=b,
    'exactly': lambda a,b:a==b,
    'more than': lambda a,b:a>b,
    'fewer than': lambda a,b:a<b,
}
def counted(bound, threshold, population, predicate):
    if type(threshold) is not int or threshold<0: raise TypeError('threshold must be Nat')
    k=sum(1 for x in population if require_bool(predicate(x)))
    return _COMPARISONS[bound](k,threshold)

def proportional(bound, fraction, population, predicate):
    fraction=Fraction(fraction)
    if not 0<=fraction<=1: raise ValueError('percentage outside 0..100')
    rows=list(population)
    k=sum(1 for x in rows if require_bool(predicate(x)))
    if not rows: return False
    return _COMPARISONS[bound](fraction.denominator*k, fraction.numerator*len(rows))

def divide(left,right):
    if type(left) not in (int,Fraction) or type(left) is not type(right):
        raise TypeError('expected same numeric operand type')
    return imperfect('DivisionByZero') if right==0 else perfect(Fraction(left)/Fraction(right))

def first(values):
    return present(values[0]) if values else ABSENT

def take(values,n):
    if type(n) is not int or n<0:raise TypeError('take requires Nat')
    return list(values[:n])

def average(values):
    if not values: return ABSENT
    if type(values[0]) not in (int,Fraction) or any(type(x) is not type(values[0]) for x in values):
        raise TypeError('mixed or nonnumeric average')
    return present(Fraction(sum(values),len(values)))

def group_by(values,key):
    groups=[]
    for value in values:
        k=key(value)
        for old_k,items in groups:
            if old_k==k:
                items.append(value);break
        else: groups.append((k,[value]))
    return groups

def unique_by(values,key):
    seen=[]; result=[]
    for value in values:
        k=key(value)
        if not any(k==other for other in seen):seen.append(k);result.append(value)
    return result

def join(left,right,predicate, *, outer=False):
    results=[]
    for a in left:
        matched=False
        for b in right:
            if require_bool(predicate(a,b)):
                matched=True; results.append((a,present(b) if outer else b))
        if outer and not matched:results.append((a,ABSENT))
    return results

def dictionary_literal(pairs):
    result=[]
    for key,value in pairs:
        for i,(old,_) in enumerate(result):
            if key==old: result[i]=(key,value);break
        else:result.append((key,value))
    return result

def checked_dictionary(pairs):
    result=[]
    for key,value in pairs:
        if any(key==old for old,_ in result):return imperfect(('DuplicateKey',key))
        result.append((key,value))
    return perfect(result)

_SEAL=object()
@dataclass(frozen=True)
class Validated:
    value: Any
    fingerprint: str
    _seal: Any
    def authentic(self):return self._seal is _SEAL

@dataclass(frozen=True)
class Assessment:
    value: Any
    concerns: Tuple[str,...]

def must(value,predicate,fingerprint):
    if require_bool(predicate(value)): return perfect(Validated(value,fingerprint,_SEAL))
    return imperfect(('RuleViolation',value,fingerprint))

def should(value,predicate,fingerprint):
    return Assessment(value,() if require_bool(predicate(value)) else (fingerprint,))

def combine(first,second):
    if first.value!=second.value:return imperfect('DifferentSubjects')
    return perfect(Assessment(first.value,first.concerns+second.concerns))

@dataclass(frozen=True)
class Event:
    at:int
    sequence:int
    value:Any

def series(events):
    result=sorted(events,key=lambda e:(e.at,e.sequence))
    if any((a.at,a.sequence)==(b.at,b.sequence) for a,b in zip(result,result[1:])):
        return imperfect('DuplicateEventKey')
    return perfect(result)

def window(events,start,end):
    if start>end:return imperfect('ReversedBounds')
    return perfect([e for e in events if start<=e.at<end])

def finite_decimal(value):
    q=Fraction(value).denominator
    for factor in (2,5):
        while q%factor==0:q//=factor
    return q==1

def escaped_text_hole(value):return html.escape(value,quote=True)

_SELECTOR_STEP=re.compile(r'(?:[A-Za-z_][A-Za-z0-9_]*(?:\[[0-9]+\])?|\*)\Z')
def compile_selector(source):
    steps=source.split(' > ')
    if not steps or any(not _SELECTOR_STEP.fullmatch(s) for s in steps):
        return imperfect('InvalidSelector')
    return perfect(tuple(steps))

def select_nodes(tree,steps):
    nodes=[tree]
    for step in steps:
        following=[]
        for node in nodes:
            if step=='*':
                if isinstance(node,list):following.extend(node)
                elif isinstance(node,dict):following.extend(node[k] for k in sorted(node))
            else:
                match=re.fullmatch(r'([A-Za-z_][A-Za-z0-9_]*)(?:\[([0-9]+)\])?',step)
                name,offset=match.groups()
                if isinstance(node,dict) and name in node:
                    child=node[name]
                    if offset is None:following.append(child)
                    elif isinstance(child,list) and int(offset)<len(child):following.append(child[int(offset)])
        nodes=following
    return nodes

def select_one(tree,steps):
    matches=select_nodes(tree,steps)
    if len(matches)>1:return imperfect(('Ambiguous',len(matches)))
    return perfect(first(matches))

@dataclass(frozen=True)
class Grant:
    effect: str
    resource: str

def authorize(required, declared, grant, resource):
    # Abstract identity check only; this does NOT implement host path/network security.
    return required in declared and grant.effect==required and grant.resource==resource

_PERSISTENCE={'accepted':0,'written':1,'durable':2}
def receipt_satisfies(requested,observed):
    return _PERSISTENCE[observed]>=_PERSISTENCE[requested]
