"""Independent M05 semantic models; Python 3.9+, no host timezone defaults."""
from __future__ import annotations

import calendar
from dataclasses import dataclass
from datetime import datetime, timedelta
from decimal import Decimal, localcontext
from fractions import Fraction
import math
from typing import Any, Callable, List, Optional, Sequence, Tuple

SEED = 20260920
UNITS = dict(nanosecond=1, microsecond=1000, millisecond=1000000,
             second=1000000000, minute=60000000000, hour=3600000000000,
             day=86400000000000, week=604800000000000)
MODES = ('TowardZero', 'Floor', 'Ceiling', 'NearestTiesEven')


def duration(value: int, unit: str) -> int:
    if type(value) is not int or value < 0:
        raise ValueError('NegativeDuration')
    return value * UNITS[unit[:-1] if unit.endswith('s') else unit]


def elapsed(start: int, end: int) -> int:
    if end < start:
        raise ValueError('NegativeDuration')
    return end - start


def rounded(value: Fraction, places: int, mode: str) -> Fraction:
    if type(places) is not int or not 0 <= places <= 1000:
        raise ValueError('places outside oracle budget')
    scaled = value * 10**places
    floor = scaled.numerator // scaled.denominator
    if mode == 'Floor':
        integer = floor
    elif mode == 'Ceiling':
        integer = -((-scaled.numerator) // scaled.denominator)
    elif mode == 'TowardZero':
        integer = abs(scaled.numerator) // scaled.denominator
        integer *= -1 if scaled < 0 else 1
    elif mode == 'NearestTiesEven':
        rest = scaled - floor
        integer = floor + int(rest > Fraction(1, 2) or
                              (rest == Fraction(1, 2) and floor % 2 != 0))
    else:
        raise ValueError('unknown rounding mode')
    return Fraction(integer, 10**places)


def decimal_literal(value: Fraction) -> str:
    """Exact finite-decimal source literal, independently verified after rendering."""
    denominator = value.denominator
    for factor in (2, 5):
        while denominator % factor == 0:
            denominator //= factor
    if denominator != 1:
        raise ValueError('non-terminating decimal')
    with localcontext() as ctx:
        ctx.prec = max(100, len(str(abs(value.numerator))) + len(str(value.denominator)) * 4)
        result = format(Decimal(value.numerator) / Decimal(value.denominator), 'f')
    if '.' not in result:
        result += '.0'
    if Fraction(result) != value:
        raise AssertionError('inexact oracle rendering')
    return result


def approximate(value: Fraction) -> float:
    try:
        result = float(value)
    except OverflowError:
        raise ValueError('Overflow')
    if not math.isfinite(result):
        raise ValueError('Overflow')
    return result


def absolute_equal(left: float, right: float, tolerance: Fraction) -> bool:
    """Explicit absolute-tolerance scenario; bind only to that published policy."""
    if tolerance < 0:
        raise ValueError('negative tolerance')
    if math.isnan(left) or math.isnan(right):
        return False
    if not math.isfinite(left) or not math.isfinite(right):
        raise ValueError('non-finite equality policy awaits contract')
    return abs(Fraction.from_float(left) - Fraction.from_float(right)) <= tolerance


@dataclass(frozen=True)
class Event:
    at: int
    sequence: int
    value: Any


def series(events: Sequence[Event]) -> List[Event]:
    keys = set()
    for event in events:
        if event.sequence < 0:
            raise ValueError('negative sequence')
        key = (event.at, event.sequence)
        if key in keys:
            raise ValueError('DuplicateEventKey')
        keys.add(key)
    return sorted(events, key=lambda event: (event.at, event.sequence))


def window(events: Sequence[Event], start: int, end: int) -> List[Event]:
    if start > end:
        raise ValueError('ReversedBounds')
    return [event for event in series(events) if start <= event.at < end]


def recent(events: Sequence[Event], span: int, reference: int) -> List[Event]:
    if span < 0:
        raise ValueError('NegativeDuration')
    return window(events, reference-span, reference)


def partition(outcomes: Sequence[Tuple[bool, Any]]) -> dict:
    return {'perfect': [(i, v) for i, (ok, v) in enumerate(outcomes) if ok],
            'imperfect': [(i, v) for i, (ok, v) in enumerate(outcomes) if not ok]}


def collect(outcomes: Sequence[Tuple[bool, Any]]) -> Tuple[bool, list]:
    parts = partition(outcomes)
    return ((False, parts['imperfect']) if parts['imperfect'] else
            (True, [value for _, value in parts['perfect']]))


def until_imperfect(items: Sequence[Any], callback: Callable) -> dict:
    completed = []
    for index, item in enumerate(items):
        ok, value = callback(item)
        if not ok:
            return dict(completed=completed, failure=(index, value), remaining=list(items[index+1:]))
        completed.append(value)
    return dict(completed=completed, failure=None, remaining=[])


def civil(year: int, month: int, day: int, hour: int = 0, minute: int = 0,
          second: int = 0, nanosecond: int = 0) -> Tuple[datetime, int]:
    if not 0 <= nanosecond < 10**9 or second == 60:
        raise ValueError('InvalidCivilTime')
    try:
        return datetime(year, month, day, hour, minute, second), nanosecond
    except ValueError:
        raise ValueError('InvalidCivilTime')


def advance_months(value: datetime, months: int, policy: str) -> datetime:
    """Scenario policies, mapped to published constructors at binding time."""
    index = value.year * 12 + value.month - 1 + months
    year, month = divmod(index, 12)
    month += 1
    if not 1 <= year <= 9999:
        raise ValueError('CalendarRange')
    last = calendar.monthrange(year, month)[1]
    if value.day <= last:
        return value.replace(year=year, month=month)
    if policy == 'reject':
        raise ValueError('MonthEnd')
    if policy == 'clamp':
        return value.replace(year=year, month=month, day=last)
    if policy == 'carry':
        return value.replace(year=year, month=month, day=last) + timedelta(days=value.day-last)
    raise ValueError('unknown month-end policy')
