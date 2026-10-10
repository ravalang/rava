#!/usr/bin/env python3
"""Generate binary64 fixtures with certified MPFR rounding intervals.

Generation is explicit; ordinary tests only read the retained fixture. MPFR is a
qualification tool, never a Rava runtime dependency. Rounding modes: nearest=0,
up=2, down=3. Inputs are exact binary64, so only the function evaluation is bounded.
"""
import argparse
import ctypes as C
from fractions import Fraction
import hashlib
import json
import math
from pathlib import Path
import random
import struct

FUNCTIONS = [(254, 'sqrt', 1), (255, 'cbrt', 1), (256, 'exp', 1),
             (257, 'log', 1), (258, 'log2', 1), (259, 'log10', 1),
             (260, 'pow', 2), (261, 'sin', 1), (262, 'cos', 1),
             (263, 'tan', 1), (264, 'asin', 1), (265, 'acos', 1),
             (266, 'atan', 1), (267, 'atan2', 2), (268, 'hypot', 2)]
SEED = 0x524156413731
NAN = '7ff8000000000000'


def bits(x):
    return NAN if math.isnan(x) else struct.pack('>d', x).hex()


def number(s):
    return struct.unpack('>d', bytes.fromhex(s))[0]


class MP(C.Structure):
    _fields_ = [('precision', C.c_long), ('sign', C.c_int),
                ('exponent', C.c_long), ('limbs', C.c_void_p)]


class Oracle:
    def __init__(self, library):
        self.lib = C.CDLL(str(library))
        ptr = C.POINTER(MP)
        signatures = {
            'init2': (None, [ptr, C.c_long]), 'clear': (None, [ptr]),
            'set_prec': (None, [ptr, C.c_long]),
            'set_d': (C.c_int, [ptr, C.c_double, C.c_int]),
            'get_d': (C.c_double, [ptr, C.c_int]),
            'get_str': (C.c_void_p, [C.c_void_p, C.POINTER(C.c_long), C.c_int, C.c_size_t, ptr, C.c_int]),
            'free_str': (None, [C.c_void_p]),
            'get_version': (C.c_char_p, []),
        }
        signatures.update({name: (C.c_int, [ptr] * (arity + 1) + [C.c_int])
                           for _, name, arity in FUNCTIONS})
        for name, (result, args) in signatures.items():
            fn = getattr(self.lib, 'mpfr_' + name)
            fn.restype, fn.argtypes = result, args
        self.values = [MP() for _ in range(4)]
        for value in self.values:
            self.lib.mpfr_init2(C.byref(value), 256)
        self.maximum_precision = 256

    def close(self):
        for value in self.values:
            self.lib.mpfr_clear(C.byref(value))

    def fraction(self, value):
        exponent = C.c_long()
        pointer = self.lib.mpfr_get_str(None, C.byref(exponent), 2, 0, C.byref(value), 0)
        try:
            text = C.string_at(pointer).decode()
        finally:
            self.lib.mpfr_free_str(pointer)
        coefficient = int(text, 2)
        shift = exponent.value - len(text.lstrip('-'))
        return Fraction(coefficient << shift) if shift >= 0 else Fraction(coefficient, 1 << -shift)

    def evaluate(self, code, name, inputs):
        x, y, low, high = self.values
        self.lib.mpfr_set_d(C.byref(x), inputs[0], 0)
        self.lib.mpfr_set_d(C.byref(y), inputs[-1], 0)
        fn = getattr(self.lib, 'mpfr_' + name)
        args = [C.byref(x)] + ([C.byref(y)] if len(inputs) == 2 else [])
        for precision in (256, 512, 1024, 2048, 4096, 8192):
            self.lib.mpfr_set_prec(C.byref(low), precision)
            self.lib.mpfr_set_prec(C.byref(high), precision)
            fn(C.byref(low), *args, 3)
            fn(C.byref(high), *args, 2)
            a = self.lib.mpfr_get_d(C.byref(low), 0)
            b = self.lib.mpfr_get_d(C.byref(high), 0)
            if bits(a) == bits(b):
                break
        else:
            raise ArithmeticError(f'unresolved rounding: {name} {[bits(x) for x in inputs]}')
        self.maximum_precision = max(self.maximum_precision, precision)
        # Special classifications and under/overflow compare exact binary64 bits.
        if not math.isfinite(a) or a == 0.0:
            return [code, [bits(x) for x in inputs], bits(a), [[bits(a), None]]]
        lower, upper = self.fraction(low), self.fraction(high)
        # Use the smallest spacing anywhere in the enclosing interval. At an
        # exact power-of-two endpoint the true value can be just below it.
        magnitude = min(abs(lower), abs(upper))
        exponent = magnitude.numerator.bit_length() - magnitude.denominator.bit_length()
        power = Fraction(1 << exponent) if exponent >= 0 else Fraction(1, 1 << -exponent)
        if magnitude < power:
            exponent -= 1
        shift = max(exponent - 52, -1074) if magnitude else -1074
        ulp = Fraction(1 << shift) if shift >= 0 else Fraction(1, 1 << -shift)
        candidates = [a] if code in (254, 255) else [math.nextafter(a, -math.inf), a, math.nextafter(a, math.inf)]
        permitted = []
        bound = Fraction(1, 2) if code in (254, 255) else Fraction(1)
        for candidate in candidates:
            if not math.isfinite(candidate):
                continue
            value = Fraction.from_float(candidate)
            error = max(abs(value - lower), abs(value - upper)) / ulp
            if error <= bound:
                reported = float(error)
                if Fraction.from_float(reported) < error:
                    reported = math.nextafter(reported, math.inf)
                permitted.append([bits(candidate), reported])
        if not permitted:
            raise ArithmeticError(f'uncertified error bound: {name} {inputs}')
        return [code, [bits(x) for x in inputs], bits(a), permitted]


def inputs_for(arity, count, rng):
    # Include sign, subnormal/normal boundaries, neighbours of powers of two,
    # singularities and the largest finite values, as well as NaN/infinities.
    special = ['0000000000000000', '8000000000000000', '0000000000000001',
               '8000000000000001', '000fffffffffffff', '0010000000000000',
               '3fefffffffffffff', '3ff0000000000000', '3ff0000000000001',
               'bff0000000000000', '4000000000000000', '400921fb54442d18',
               '4010000000000000', '7fefffffffffffff', 'ffefffffffffffff',
               '7ff0000000000000', 'fff0000000000000', NAN]
    if arity == 1:
        for x in special:
            yield [number(x)]
    else:
        for x in special:
            for y in special:
                yield [number(x), number(y)]
    for i in range(count):
        values = []
        for _ in range(arity):
            if i % 4 == 0:
                x = rng.uniform(-1, 1)
            elif i % 4 == 1:
                x = rng.uniform(-750, 750)
            else:
                x = number(f'{rng.getrandbits(64):016x}')
            values.append(x)
        yield values


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--mpfr', type=Path, default=Path('/opt/homebrew/opt/mpfr/lib/libmpfr.dylib'))
    parser.add_argument('--output', type=Path, default=Path(__file__).parent / 'fixtures/float64-functions.json')
    parser.add_argument('--count', type=int, default=20000)
    args = parser.parse_args()
    oracle = Oracle(args.mpfr)
    rng = random.Random(SEED)
    rows = []
    try:
        for code, name, arity in FUNCTIONS:
            before = len(rows)
            for inputs in inputs_for(arity, args.count, rng):
                rows.append(oracle.evaluate(code, name, inputs))
            if name == 'atan2':
                for a in range(1, 65):
                    for b in range(1, 65):
                        for shift in (0, 512, 1024):
                            for sign_a, sign_b in ((1,1),(-1,1),(1,-1),(-1,-1)):
                                inputs=[math.ldexp(sign_a*a, -1074+shift), math.ldexp(sign_b*b, -1074+shift)]
                                rows.append(oracle.evaluate(code,name,inputs))
                for boundary_bits in ('3fda827999fcef32','20b0000000000000'):
                    center=int(boundary_bits,16)
                    for delta in (-1,0,1):
                        boundary=number(f'{center+delta:016x}')
                        for shift in (-500,0,500):
                            for sign_a,sign_b in ((1,1),(-1,1),(1,-1),(-1,-1)):
                                pair=[math.ldexp(sign_a*boundary,shift),math.ldexp(sign_b,shift)]
                                rows.append(oracle.evaluate(code,name,pair))
                                rows.append(oracle.evaluate(code,name,list(reversed(pair))))
            print(f'{name}: {len(rows)-before} certified cases', flush=True)
        result = {'schema': 'rava.float64-oracle', 'version': 1, 'seed': SEED,
                  'random_cases_per_function': args.count,
                  'oracle': {'name': 'MPFR', 'version': oracle.lib.mpfr_get_version().decode(),
                             'library_sha256': hashlib.sha256(args.mpfr.read_bytes()).hexdigest(),
                             'generator_sha256': hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
                             'maximum_precision': oracle.maximum_precision},
                  'special_error_policy': 'Zero, underflow, overflow and non-finite classifications compare exact bits; null error bounds are excluded from measured finite nonzero maxima.',
                  'row_fields': ['operation', 'inputs', 'correctly_rounded', 'permitted_bits_and_error_bound_ulp'],
                  'cases': rows}
        data = (json.dumps(result, separators=(',', ':'), allow_nan=False) + '\n').encode()
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_bytes(data)
        print(f'{len(rows)} cases; sha256 {hashlib.sha256(data).hexdigest()}; {len(data)} bytes', flush=True)
    finally:
        oracle.close()


if __name__ == '__main__':
    main()
