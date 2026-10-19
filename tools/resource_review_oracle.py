"""Independent exact-value models used by M05 source/host boundary tests.

These functions use Python integers, Fraction and civil calendar arithmetic;
none invokes the Rava compiler or its Rust runtime.
"""
from __future__ import annotations
from dataclasses import dataclass
from fractions import Fraction
import calendar
import random
from typing import Iterable, List, Optional, Sequence, Tuple, TypeVar

ROUNDING_MODES = ('TowardZero', 'Floor', 'Ceiling', 'NearestTiesEven')
UNITS = {'nanosecond': 1, 'microsecond': 1000, 'millisecond': 1000000,
         'second': 1000000000, 'minute': 60000000000, 'hour': 3600000000000,
         'day': 86400000000000, 'week': 604800000000000}


def rounded(value: Fraction, places: int, mode: str) -> Fraction:
    if places < 0 or mode not in ROUNDING_MODES:
        raise ValueError('nonnegative decimal places and a declared mode required')
    scale = 10 ** places
    scaled = value * scale
    lower, remainder = divmod(scaled.numerator, scaled.denominator)
    if mode == 'Floor':
        integer = lower
    elif mode == 'Ceiling':
        integer = lower + bool(remainder)
    elif mode == 'TowardZero':
        integer = lower + (scaled < 0 and bool(remainder))
    else:
        twice = remainder * 2
        integer = lower + (twice > scaled.denominator or
                           (twice == scaled.denominator and lower % 2 != 0))
    return Fraction(integer, scale)


def number_output(value: Fraction) -> str:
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


def decimal_literal(numerator: int, places: int) -> str:
    if places < 0:
        raise ValueError('places must be nonnegative')
    sign = '-' if numerator < 0 else ''
    denominator = 10 ** places
    whole, fraction = divmod(abs(numerator), denominator)
    if places == 0:
        return f'{sign}{whole}.0'
    return f'{sign}{whole}.{fraction:0{places}d}'


def rounding_inputs(seed: int = 20260920, count: int = 256):
    rng = random.Random(seed)
    for index in range(count):
        places = rng.randrange(0, 9)
        source_places = rng.randrange(places, places + 9)
        numerator = rng.randrange(-(10 ** 32), 10 ** 32)
        if index % 3 == 0:
            # Exactly halfway between adjacent output values, both signs/parities.
            numerator = (2 * rng.randrange(-5000, 5001) + 1) * 5
            source_places = places + 1
        literal = decimal_literal(numerator, source_places)
        value = Fraction(numerator, 10 ** source_places)
        mode = ROUNDING_MODES[index % len(ROUNDING_MODES)]
        yield index, literal, value, places, mode, rounded(value, places, mode)


def relative_path(value: str) -> Optional[str]:
    """The portable lexical path contract, before filesystem authorization."""
    if not value or value.startswith('/') or '\0' in value or '\\' in value:
        return None
    parts = value.split('/')
    if '..' in parts:
        return None
    normalized = [part for part in parts if part not in ('', '.')]
    return '/'.join(normalized) if normalized else None


@dataclass(frozen=True)
class Event:
    at: int
    sequence: int
    value: int


def make_series(events: Iterable[Event]) -> Tuple[Event, ...]:
    items = tuple(events)
    if any(item.sequence < 0 for item in items):
        raise ValueError('negative sequence')
    keys = [(item.at, item.sequence) for item in items]
    if len(set(keys)) != len(keys):
        raise ValueError('DuplicateEventKey')
    return tuple(sorted(items, key=lambda item: (item.at, item.sequence)))


def window(events: Sequence[Event], start: int, end: int) -> Tuple[Event, ...]:
    if start > end:
        raise ValueError('ReversedBounds')
    return tuple(item for item in events if start <= item.at < end)


def recent(events: Sequence[Event], duration: int, reference: int) -> Tuple[Event, ...]:
    if duration < 0:
        raise ValueError('NegativeDuration')
    return window(events, reference - duration, reference)


def elapsed(start: int, end: int) -> int:
    if end < start:
        raise ValueError('NegativeDuration')
    return end - start


def shift_months(year: int, month: int, day: int, count: int, clamp: bool):
    if not 1 <= month <= 12 or not 1 <= day <= calendar.monthrange(year, month)[1]:
        raise ValueError('invalid civil date')
    shifted = year * 12 + (month - 1) + count
    new_year, zero_month = divmod(shifted, 12)
    new_month = zero_month + 1
    last = calendar.monthrange(new_year, new_month)[1]
    if day > last and not clamp:
        raise ValueError('end-of-month rejection')
    return new_year, new_month, min(day, last)
