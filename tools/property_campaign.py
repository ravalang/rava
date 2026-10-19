#!/usr/bin/env python3
"""Seeded typed programs checked against Python arithmetic and both Rava engines."""
from __future__ import annotations
import argparse
from fractions import Fraction
import json
from pathlib import Path
import random
import tempfile

from functional_acceptance import FunctionalQualification, PROFILE
from functional_oracle import output as oracle_output
from native_qualification import source_case
from native_smoke import cargo_artifacts

ROOT = Path(__file__).resolve().parent.parent
FAMILIES = ('integer', 'boolean', 'record', 'generic', 'closure', 'option', 'list', 'exact')



def shown(value: Fraction) -> str:
    """A Number as Rava shows it, found by searching for a power of ten its denominator divides:
    the exact decimal when there is one, otherwise the reduced fraction."""
    for places in range(64):
        scale = 10 ** places
        if scale % value.denominator == 0:
            digits = str(abs(value.numerator) * (scale // value.denominator)).rjust(places + 1, '0')
            sign = '-' if value < 0 else ''
            return sign + digits if places == 0 else f'{sign}{digits[:-places]}.{digits[-places:]}'
    return f'{value.numerator}/{value.denominator}'

def expression(rng, depth):
    if not depth or rng.randrange(4) == 0:
        value = rng.randrange(-(1 << rng.choice((4, 32, 96))), 1 << rng.choice((4, 32, 96)))
        return str(value), value
    left, a = expression(rng, depth - 1)
    right, b = expression(rng, depth - 1)
    op = rng.choice(('plus', 'minus', 'times'))
    return f'({left} {op} {right})', {'plus': a + b, 'minus': a - b, 'times': a * b}[op]


def generated(seed, index, depth=4):
    rng = random.Random((seed << 32) + index)
    family = FAMILIES[index % len(FAMILIES)]
    left, a = expression(rng, depth)
    right, b = expression(rng, depth)
    prefix, result, body, expected = '', 'Int', f'return {left}', f'{a}\n'
    if family == 'boolean':
        result, body = 'Bool', f'return ({left} < {right}) and (({right} is {b}) or false)'
        expected = ('true' if a < b else 'false') + '\n'
    elif family == 'record':
        prefix = 'type Box has\n  value of Int\n'
        body = f'let box be Box {{ value: {left} }}\nreturn box.value plus {right}'
        expected = f'{a+b}\n'
    elif family == 'generic':
        prefix = 'def identity with any Item(value of Item) ret Item =\n  return value\n'
        body = f'return call identity(value: {left}) minus call identity(value: {right})'
        expected = f'{a-b}\n'
    elif family == 'closure':
        body = f'let offset be {left}\nlet add be function(value of Int) ret Int =\n  return value plus offset\nreturn call add(value: {right})'
        expected = f'{a+b}\n'
    elif family == 'option':
        present = rng.choice((True, False))
        body = (f'let value as Option of Int be {"present with " + left if present else "absent"}\n'
                f'return when value\n  is present with item then\n    yield item\n  is absent then\n    yield {right}')
        expected = f'{a if present else b}\n'
    elif family == 'list':
        body = (f'let values be [{left}, {right}]\nreturn when values\n'
                '  is empty then\n    yield 0\n  has first as head and rest as tail then\n    yield head')
    elif family == 'exact':
        denominator = rng.randrange(1, 100)
        value = Fraction(a, denominator) + Fraction(b, denominator + 1)
        expected = f'perfect({shown(value)})\n'
        result = 'Outcome of Number because ArithmeticIssue'
        body = (f'let first_value be ({left} / {denominator})?\n'
                f'let second_value be ({right} / {denominator+1})?\nreturn perfect with first_value plus second_value')
    text = prefix + f'def main() ret {result} =\n' + ''.join('  ' + line + '\n' for line in body.splitlines())
    # A separately implemented source parser/evaluator also checks the generator's oracle.
    assert oracle_output(text) == expected, (family, text, expected)
    return source_case(f'{family}_{index:05}_depth_{depth}', text, profile=PROFILE, output=expected)


def check_properties(q, case):
    before = len(q.results)
    q.source_test(case)
    q.reference_test(case)
    source, _ = q.new_source(case.source)
    formatted = q.invoke(['format', source, '--stdout'])
    processes = [formatted]
    problem = q.process_problem(formatted)
    if not problem:
        source.write_text(formatted.stdout)
        again = q.invoke(['format', source, '--stdout'])
        checked = q.invoke(['check', source, '--json'])
        processes.extend([again, checked])
        problem = q.process_problem(again) or q.process_problem(checked)
        try:
            if not problem and (again.stdout != formatted.stdout or oracle_output(formatted.stdout) != case.output):
                problem = 'formatting changed semantics or was not idempotent'
        except ValueError as error:
            problem = f'formatted source rejected by the independent oracle: {error}'
    q.record('format_' + case.name, not problem, category='property_format',
             processes=processes, problem=problem, source=case.source)
    return any(r['status'] != 'passed' for r in q.results[before:])


def run(workspace, report, count, seed):
    compiler, runtime = cargo_artifacts(workspace)
    q = FunctionalQualification(compiler, runtime, report, profile=PROFILE, timeout=60,
                                reference=True, seed=seed, generated=count, malformed=0)
    with tempfile.TemporaryDirectory(prefix='rava typed properties ') as folder:
        q.root = Path(folder)
        for index in range(count):
            case = generated(seed, index)
            if check_properties(q, case):
                # Bounded structural shrinking: regenerate the same typed family with
                # successively shallower trees, retaining each still-failing candidate.
                for depth in (3, 2, 1, 0):
                    candidate = generated(seed, index, depth)
                    if len(candidate.source) < len(case.source):
                        if check_properties(q, candidate):
                            case = candidate
                break
    result = q.write_report()
    result['families'] = list(FAMILIES)
    result['generator'] = 'typed-v1'
    report.write_text(json.dumps(result, indent=2) + '\n')
    return result


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--workspace', type=Path, default=ROOT)
    p.add_argument('--report', type=Path, required=True)
    p.add_argument('--cases', type=int, default=24)
    p.add_argument('--seed', type=int, default=20260923)
    a = p.parse_args()
    if not 1 <= a.cases <= 10000 or not 0 <= a.seed < 2**32:
        p.error('cases must be 1..10000 and seed a 32-bit unsigned integer')
    report = run(a.workspace, a.report.resolve(), a.cases, a.seed)
    print(f'Typed properties: {report["counts"]}', flush=True)
    return 0 if report['success'] else 1


if __name__ == '__main__':
    raise SystemExit(main())
