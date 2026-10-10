"""Source programs derived from M05 contracts and independent exact models."""
from __future__ import annotations
from dataclasses import dataclass
from typing import Optional, Tuple
import random
from resource_review_oracle import (ROUNDING_MODES, UNITS, Event, rounded,
    number_output, decimal_literal, rounding_inputs, relative_path, make_series,
    window, shift_months)
from value_qualification import literal

@dataclass(frozen=True)
class Case:
    name: str
    source: str
    output: Optional[str] = None
    diagnostic: Optional[str] = None
    rules: Tuple[str, ...] = ()


def main(body: str, ty: str = 'Bool', effects: str = '', parameters: str = '') -> str:
    required = ' requires ['+effects+']' if effects else ''
    return f'def main({parameters}) ret {ty}{required} =\n' + ''.join('  '+line+'\n' for line in body.splitlines())


def boolean(value: bool) -> str:
    return 'true\n' if value else 'false\n'


def fixed_cases():
    for name,text in [('plain','alpha/beta'),('dots','./alpha/./beta'),('unicode','café/😀'),('empty',''),('root','/'),('absolute','/tmp/file'),('parent','alpha/../beta'),('nul','a\0b'),('backslash','a\\b'),('dot_only','.')]:
        source=main('return when call path(value: '+literal(text)+')\n  is perfect with value then\n    yield true\n  is imperfect with issue then\n    yield false')
        yield Case('path_'+name,source,boolean(relative_path(text) is not None),rules=('R054',))
    for index,(left,right) in enumerate([('./a','a'),('a/./b','a/b'),('café/./😀','café/😀')]):
        yield Case('normalized_paths_'+str(index),main('return call path(value: '+literal(left)+') is call path(value: '+literal(right)+')'),'true\n',rules=('R054',))
    for index,text in enumerate(['','café 😀','a\0b','\u007f\u0080\u07ff\u0800\ud7ff\ue000\uffff\U00010000\U0010ffff','one\r\ntwo\nthree\tend']):
        body='let original be '+literal(text)+'\nreturn when call decode utf8(from: call encode utf8(from: original))\n  is perfect with decoded then\n    yield decoded is original\n  is imperfect with issue then\n    yield false'
        yield Case('strict_utf8_roundtrip_'+str(index),main(body),'true\n',rules=('R012',))
    for unit,nanos in UNITS.items():
        for count in [0,1,2,2**100+1]:
            spelling=unit if count==1 else unit+'s'
            expression=f'{count} {spelling} is call duration(nanoseconds: {count*nanos})'
            yield Case(f'duration_{unit}_{count}',main('return '+expression),'true\n',rules=('R050',))
    for index,(start,difference) in enumerate([(0,0),(-1,1),(-10**100,2*10**100),(10**120,10**110+1)]):
        body=f'let start be call instant(nanoseconds: {start})\nlet duration be call duration(nanoseconds: {difference})\nlet end be call add duration(to: start, duration: duration)\nreturn when call elapsed(from: start, to: end)\n  is perfect with actual then\n    yield actual is duration and end is call instant(nanoseconds: {start+difference})\n  is imperfect with issue then\n    yield false'
        yield Case('exact_time_roundtrip_'+str(index),main(body),'true\n',rules=('R050','R051'))
    yield Case('reverse_elapsed',main('return when call elapsed(from: call instant(nanoseconds: 1), to: call instant(nanoseconds: 0))\n  is perfect with value then\n    yield false\n  is imperfect with issue then\n    yield issue is TimeIssue.NegativeDuration'),'true\n',rules=('R051',))
    for value in ['2024-02-29T12:00:00','2000-02-29T23:59:59.999999999','2023-02-29T12:00:00','1900-02-29T00:00:00','2016-12-31T23:59:60','2024-01-01T25:00:00','garbage']:
        expected=value in ['2024-02-29T12:00:00','2000-02-29T23:59:59.999999999']
        body='return when call civil time(value: '+literal(value)+')\n  is perfect with civil then\n    yield true\n  is imperfect with issue then\n    yield false'
        yield Case('civil_parse_'+str(len(value))+'_'+value.replace(':','_').replace('.','_'),main(body),boolean(expected),rules=('R051',))
    for name,statement in [('duration_under_int','return 1 second'),('integer_plus_duration','return 1 + 1 second')]:
        yield Case(name,main(statement,'Int'),diagnostic='E_TYPE',rules=('R050',))
    for name,typ,field in [('file_handle','FileRead','_storage: 1'),('cell_handle','Cell of (Int)','_task: 0, _grant: 0, _value: 42'),('duration_handle','Duration','_storage: -1')]:
        constructor=typ.split(' of ')[0]
        source=main(f'let fake as {typ} be {constructor} {{ {field} }}\nreturn true')
        yield Case('opaque_constructor_'+name,source,diagnostic='E_TYPE',rules=('R054',))


    for name,typ,fields in [('reader','FileRead','_storage: 1'),('writer','FileWrite','_storage: 1'),('state','State','_storage: 1'),('clock','Clock','_storage: 1'),('duration','Duration','_storage: -1'),('instant','Instant','_storage: 1'),('bytes','Bytes','_storage: "00"'),('cell','Cell of (Int)','_task: 0, _grant: 0, _value: 42')]:
        source='alias Forged to '+typ+'\n'+main('let value be Forged { '+fields+' }\nreturn true')
        yield Case('opaque_alias_constructor_'+name,source,diagnostic='E_TYPE',rules=('R013','R054'))
    for name,typ in [('reader','FileRead'),('writer','FileWrite'),('state','State'),('clock','Clock')]:
        for qualified in [False,True]:
            typename='Core.'+typ if qualified else typ
            source=main('let value be '+typename+' { _storage: 1 }\nreturn true')
            yield Case('opaque_namespace_constructor_'+name+'_'+str(qualified),source,diagnostic='E_TYPE',rules=('R054',))
        source='alias Reader to '+typ+'\ndef reveal(from authority of Reader) ret Int =\n  return authority._storage\n'
        yield Case('opaque_alias_projection_'+name,source,diagnostic='E_TYPE',rules=('R054',))


def event_source(item: Event) -> str:
    return 'Event { at: call instant(nanoseconds: '+str(item.at)+'), sequence: '+str(item.sequence)+', value: '+str(item.value)+' }'


def temporal_cases(seed: int = 20260920, count: int = 64):
    rng=random.Random(seed ^ 0x5150)
    for index in range(count):
        offset=rng.choice([0,-10**100,10**120])
        events=[Event(offset+rng.randrange(-10,11),i,rng.randrange(-100,101)) for i in range(rng.randrange(1,16))]
        rng.shuffle(events)
        start=offset+rng.randrange(-12,13);end=start+rng.randrange(0,20)
        expected=window(make_series(events),start,end)
        body='let events be ['+', '.join(event_source(e) for e in events)+']\nreturn when call make series(events: events)\n  is perfect with series then\n    yield when call window events(in: series, from: call instant(nanoseconds: '+str(start)+'), until: call instant(nanoseconds: '+str(end)+'))\n      is perfect with selected then\n        yield from selected.events as event\n          then transform each to event.value as value\n      is imperfect with issue then\n        yield [999999]\n  is imperfect with issue then\n    yield [999998]'
        yield Case('generated_temporal_'+str(index),main(body,'List of Int'),'['+', '.join(str(e.value) for e in expected)+']\n',rules=('R050','R051'))


def rounding_cases(seed: int = 20260920, count: int = 128):
    for index,text,value,places,mode,expected in rounding_inputs(seed,count):
        expression=f'call round number(value: {text}, places: {places}, mode: RoundingMode.{mode})'
        yield Case('generated_rounding_'+str(index),main('return '+expression,'Number'),number_output(expected)+'\n',rules=('R009','R010'))


def calendar_cases():
    for index,(year,month,day,months,clamp) in enumerate([(2024,1,31,1,True),(2023,1,31,1,True),(2000,2,29,12,True),(2024,3,31,-1,True),(2024,1,15,-13,False),(2024,1,31,1,False)]):
        source=f'{year:04d}-{month:02d}-{day:02d}T12:34:56'
        try:
            y,m,d=shift_months(year,month,day,months,clamp)
            wanted=f'{y:04d}-{m:02d}-{d:02d}T12:34:56'
        except ValueError:
            wanted=None
        # Compare successful opaque values through independently parsed civil input.
        success='yield when call civil time(value: '+literal(wanted or source)+')\n          is perfect with expected then\n            yield changed is expected\n          is imperfect with issue then\n            yield false' if wanted else 'yield false'
        failure='yield false' if wanted else 'yield issue is CalendarIssue.MonthEnd'
        context='CalendarContext { version: "jiff-tzdb-0.1.8", calendar: Calendar.Gregorian, zone: "UTC", gap: GapPolicy.Reject, overlap: OverlapPolicy.Reject, month_end: MonthEndPolicy.'+('Constrain' if clamp else 'Reject')+' }'
        body='let context be '+context+'\nreturn when call civil time(value: '+literal(source)+')\n  is perfect with original then\n    yield when call calendar advance(from: original, by: CalendarPeriod { months: '+str(months)+', days: 0, nanoseconds: 0 }, using: context)\n      is perfect with changed then\n        '+success+'\n      is imperfect with issue then\n        '+failure+'\n  is imperfect with issue then\n    yield false'
        yield Case('calendar_month_boundary_'+str(index),main(body),'true\n',rules=('R051',))


def calendar_nanosecond_cases():
    """Civil results beyond i64 nanoseconds, computed with integer day arithmetic."""
    from datetime import date, timedelta
    values=[-(2**63)-1,-(2**63),-(2**63)+1,-10**19,-1,0,1,
            2**63-1,2**63,2**63+1,10**19,31_536_000_000_000_000_000]
    for index,nanoseconds in enumerate(values):
        days,remainder=divmod(nanoseconds,86_400_000_000_000)
        target=date(1970,1,1)+timedelta(days=days)
        seconds,fraction=divmod(remainder,1_000_000_000)
        hours,seconds=divmod(seconds,3600);minutes,seconds=divmod(seconds,60)
        expected=target.isoformat()+f'T{hours:02d}:{minutes:02d}:{seconds:02d}'
        if fraction:expected+='.'+f'{fraction:09d}'.rstrip('0')
        context='CalendarContext { version: "jiff-tzdb-0.1.8", calendar: Calendar.Gregorian, zone: "UTC", gap: GapPolicy.Reject, overlap: OverlapPolicy.Reject, month_end: MonthEndPolicy.Reject }'
        body='let context be '+context+'\nreturn when call civil time(value: "1970-01-01T00:00:00")\n  is perfect with original then\n    yield when call calendar advance(from: original, by: CalendarPeriod { months: 0, days: 0, nanoseconds: '+str(nanoseconds)+' }, using: context)\n      is perfect with changed then\n        yield when call civil time(value: '+literal(expected)+')\n          is perfect with expected then\n            yield changed is expected\n          is imperfect with issue then\n            yield false\n      is imperfect with issue then\n        yield false\n  is imperfect with issue then\n    yield false'
        yield Case('calendar_exact_nanoseconds_'+str(index),main(body),'true\n',rules=('R051',))
