"""Independent temporal, calendar, approximation and sequential source expectations."""
from __future__ import annotations
from fractions import Fraction
import random
from m05_cases import Case, function, outcome_bool, string
from m05_oracles import Event, SEED, series, window, recent

CALENDAR_VERSION = 'jiff-tzdb-0.1.8'
ELABORATION = 'design20 checked Instant/CivilTime constructors and explicit CalendarContext'


def instant(value):
    return 'call instant(nanoseconds: '+str(value)+')'


def natural(value):
    return ('when call as natural(value: '+str(value)+')\n'
            '  is perfect with value then\n    yield value\n'
            '  is imperfect with reason then\n    return false')


def unwrap(name, expression):
    return ('let '+name+' be when '+expression+'\n  is perfect with value then\n    yield value\n'
            '  is imperfect with reason then\n    return false\n')


def event_source(events):
    prefix = ''
    values = []
    for index, event in enumerate(events):
        prefix += 'let seq'+str(index)+' be '+natural(event.sequence)+'\n'
        values.append('Event { at: '+instant(event.at)+', sequence: seq'+str(index)+', value: '+str(event.value)+' }')
    return prefix+'let events as List of (Event of (Int)) be ['+', '.join(values)+']\n'


def expected_events(events, expression='value.events'):
    # Independent structural expectations without relying on runtime formatting.
    if not events:
        return expression+' is expected_empty'
    return (expression+' is ['+', '.join('Event { at: '+instant(e.at)+', sequence: '+
        'call size(of: ['+', '.join('0' for _ in range(e.sequence))+']), value: '+str(e.value)+' }' for e in events)+']').replace('call size(of: [])', 'call size(of: zero_items)')


def temporal_cases(count=32, seed=SEED):
    cases = []
    def add(name, body):
        cases.append(Case(name, function(body), rules=('R050','R051'), elaboration=ELABORATION))
    for index, (start, end) in enumerate(((0,0),(-1,0),(-10**100,10**110),(10**90,10**90+2**80),(1,0))):
        expr = 'call elapsed(from: '+instant(start)+', to: '+instant(end)+')'
        success = 'value is '+str(end-start)+' nanoseconds' if end >= start else 'false'
        failure = 'reason is TimeIssue.NegativeDuration' if end < start else 'false'
        add('elapsed_'+str(index), 'return '+outcome_bool(expr, success, failure))
        if end >= start:
            add('add_duration_'+str(index), 'return call add duration(to: '+instant(start)+', duration: '+
                str(end-start)+' nanoseconds) is '+instant(end))
    rng = random.Random(seed ^ 0x505)
    lists = [[], [Event(0,0,10)], [Event(2,0,20),Event(-1,1,11),Event(-1,0,10),Event(2,1,21)]]
    for _ in range(count):
        keys = rng.sample([(at,seq) for at in range(-8,9) for seq in range(4)], rng.randrange(1,20))
        lists.append([Event(at,seq,index) for index,(at,seq) in enumerate(keys)])
    for index, events in enumerate(lists):
        base = 'let zero_items as List of Int be []\nlet expected_empty as List of (Event of (Int)) be []\n'+event_source(events)
        add('series_sort_'+str(index), base+'return '+outcome_bool('call make series(events: events)',expected_events(series(events))))
        base += unwrap('ordered', 'call make series(events: events)')
        for start,end in ((-1,2),(0,0),(2,-1),(-10**100,10**100)):
            expr = 'call window events(in: ordered, from: '+instant(start)+', until: '+instant(end)+')'
            expected = expected_events(window(events,start,end)) if start <= end else 'false'
            issue = 'reason is TimeIssue.ReversedBounds' if start > end else 'false'
            add('window_'+str(index)+'_'+str(start)+'_'+str(end),base+'return '+outcome_bool(expr,expected,issue))
        for span,ref in ((0,0),(2,2),(10**100,10**90)):
            expr = 'call recent events(in: ordered, duration: '+str(span)+' nanoseconds, reference: '+instant(ref)+')'
            add('recent_'+str(index)+'_'+str(span),base+'return '+outcome_bool(expr,expected_events(recent(events,span,ref))))
        if events:
            duplicate = event_source(events+[Event(events[0].at,events[0].sequence,999)])
            add('duplicate_key_'+str(index),duplicate+'return '+outcome_bool('call make series(events: events)',
                'false','reason is SeriesIssue.DuplicateEventKey'))
    return cases


def context(gap='Reject', overlap='Reject', month_end='Constrain', zone='America/New_York', version=CALENDAR_VERSION):
    return ('CalendarContext { version: '+string(version)+', calendar: Calendar.Gregorian, zone: '+string(zone)+
            ', gap: GapPolicy.'+gap+', overlap: OverlapPolicy.'+overlap+', month_end: MonthEndPolicy.'+month_end+' }')


def calendar_cases():
    cases = []
    def add(name, body):
        cases.append(Case(name,function(body),rules=('R051',),elaboration=ELABORATION))
    for index,value in enumerate(('2023-02-29T00:00:00','1900-02-29T00:00:00','2024-04-31T00:00:00',
                                  '2016-12-31T23:59:60','2024-01-01T24:00:00','2024-13-01T00:00:00')):
        add('civil_invalid_'+str(index),'return '+outcome_bool('call civil time(value: '+string(value)+')',
            'false','reason is CalendarIssue.InvalidCivilTime'))
    for index,value in enumerate(('2000-02-29T00:00:00','2024-02-29T23:59:59.999999999','2024-01-01T00:00:00')):
        add('civil_valid_'+str(index),'return '+outcome_bool('call civil time(value: '+string(value)+')'))
    scenarios = [
        ('month_clamp_leap','2024-01-31T12:00:00',1,0,'2024-02-29T12:00:00',None,context(zone='UTC')),
        ('month_clamp_common','2023-01-31T12:00:00',1,0,'2023-02-28T12:00:00',None,context(zone='UTC')),
        ('month_reject','2024-01-31T12:00:00',1,0,None,'MonthEnd',context(month_end='Reject',zone='UTC')),
        ('year_edge','2023-12-31T12:00:00',1,0,'2024-01-31T12:00:00',None,context(zone='UTC')),
        ('year_leap_clamp','2024-02-29T12:00:00',12,0,'2025-02-28T12:00:00',None,context(zone='UTC')),
        ('negative_month','2024-03-31T12:00:00',-1,0,'2024-02-29T12:00:00',None,context(zone='UTC')),
        ('negative_day','2024-03-01T12:00:00',0,-1,'2024-02-29T12:00:00',None,context(zone='UTC')),
        ('gap_reject','2024-03-09T02:30:00',0,1,None,'Gap',context()),
        ('gap_earlier','2024-03-09T02:30:00',0,1,'2024-03-10T01:30:00',None,context(gap='Earlier')),
        ('gap_later','2024-03-09T02:30:00',0,1,'2024-03-10T03:30:00',None,context(gap='Later')),
        ('overlap_reject','2024-11-02T01:30:00',0,1,None,'Overlap',context()),
        ('overlap_earlier','2024-11-02T01:30:00',0,1,'2024-11-03T01:30:00',None,context(overlap='Earlier')),
        ('overlap_later','2024-11-02T01:30:00',0,1,'2024-11-03T01:30:00',None,context(overlap='Later')),
        ('unknown_version','2024-01-01T00:00:00',0,1,None,'UnknownVersion',context(version='unknown-test-version')),
        ('unknown_zone','2024-01-01T00:00:00',0,1,None,'UnknownZone',context(zone='Unknown/Test')),
    ]
    for name, start, months, days, end, issue, ctx in scenarios:
        body = unwrap('start','call civil time(value: '+string(start)+')')
        if end:
            body += unwrap('expected','call civil time(value: '+string(end)+')')
        expr = ('call calendar advance(from: start, by: CalendarPeriod { months: '+str(months)+
                ', days: '+str(days)+', nanoseconds: 0 }, using: '+ctx+')')
        body += 'return '+outcome_bool(expr,'value is expected' if end else 'false',
                                     'reason is CalendarIssue.'+issue if issue else 'false')
        add('calendar_'+name,body)
    return cases


def approximate_cases():
    cases = []
    # Ties exactly at 1+2^-53 and 1+3*2^-53; second chooses the even upper neighbour.
    from m05_oracles import approximate, decimal_literal
    for index,value in enumerate((Fraction(1)+Fraction(1,2**53), Fraction(1)+Fraction(3,2**53),
                                   Fraction(-1)-Fraction(1,2**53),Fraction(1,2**1075))):
        body = unwrap('actual','call approximate(value: '+decimal_literal(value)+')')
        body += unwrap('expected','call approximate(value: '+decimal_literal(Fraction.from_float(approximate(value)))+')')
        body += unwrap('zero','call approximate(value: 0.0)')
        body += 'return call approximately equal(left: actual, right: expected, tolerance: zero)'
        cases.append(Case('float_tie_'+str(index),function(body),rules=('R009',)))
    base = unwrap('large','call approximate(value: 1.0e308)')+unwrap('negative','call approximate(value: -1.0e308)')
    base += 'let positive_inf be call approximate add(left: large, right: large)\n'
    base += 'let negative_inf be call approximate add(left: negative, right: negative)\n'
    base += 'let nan be call approximate add(left: positive_inf, right: negative_inf)\n'
    base += unwrap('zero','call approximate(value: 0.0)')
    cases.append(Case('nan_comparison_false',function(base+'return not call approximately equal(left: nan, right: nan, tolerance: zero)'),rules=('R009',)))
    for value,tolerance,expected in (('0.25','0.25',True),('0.25','0.125',False),('0.0','-0.5',False)):
        body = unwrap('left','call approximate(value: 0.0)')+unwrap('right','call approximate(value: '+value+')')
        body += unwrap('tolerance','call approximate(value: '+tolerance+')')
        body += 'return '+('' if expected else 'not ')+'call approximately equal(left: left, right: right, tolerance: tolerance)'
        cases.append(Case('float_tolerance_'+str(len(cases)),function(body),rules=('R009',)))
    body = ('let places as List of Int be [0, 0]\nlet receipt be call round with receipt(value: -1.005, '
            'places: call size(of: places), mode: RoundingMode.NearestTiesEven)\n'
            'return receipt.original is -1.005 and receipt.rounded is -1.0')
    cases.append(Case('round_receipt_original',function(body),rules=('R009',)))
    return cases


def batch_cases():
    cases=[]
    header='type Issue is either\n  Bad with Int\n'
    typ='List of (Outcome of Int because Issue)'
    values='[perfect with 10, imperfect with Issue.Bad with 20, perfect with 30, imperfect with Issue.Bad with 40]'
    prefix='let outcomes as '+typ+' be '+values+'\n'
    one='call index(value: call size(of: [0]))'
    three='call index(value: call size(of: [0, 0, 0]))'
    indexed='[Indexed { index: '+one+', value: Issue.Bad with 20 }, Indexed { index: '+three+', value: Issue.Bad with 40 }]'
    body=prefix+'return '+outcome_bool('call collect perfect(in: outcomes)','false','reason.issues is '+indexed)
    cases.append(Case('batch_collect_all_indices',header+function(body),rules=('R015',)))
    body=prefix+'let result be call partition outcomes(in: outcomes)\n'
    body+='let empty as List of Int be []\nreturn result.imperfect is '+indexed+' and result.perfect is ['
    body+='Indexed { index: call index(value: call size(of: empty)), value: 10 }, '
    body+='Indexed { index: call index(value: call size(of: [0, 0])), value: 30 }]'
    cases.append(Case('batch_partition_order',header+function(body),rules=('R015',)))
    for count in (0,1,8):
        body='let outcomes as '+typ+' be ['+', '.join('perfect with '+str(i) for i in range(count))+']\n'
        body+='let expected as List of Int be ['+', '.join(str(i) for i in range(count))+']\n'
        body+='return '+outcome_bool('call collect perfect(in: outcomes)','value is expected')
        cases.append(Case('batch_collect_success_'+str(count),header+function(body),rules=('R015',)))
    effects='FileRead, FileWrite, Network, Clock, Random, Console, State, Task'
    callback=function('return when item < 0 then (imperfect with Issue.Bad with item) otherwise (perfect with item * 2)',
                      'Outcome of Int because Issue','process','item of Int')
    for index,items in enumerate(([],[1,2,3],[-1,2,3],[1,-2,3],[1,2,-3])):
        from m05_oracles import until_imperfect
        expected=until_imperfect(items,lambda x:(False,x) if x<0 else (True,x*2))
        body='let items as List of Int be ['+', '.join(map(str,items))+']\n'
        body+='let result be call process until imperfect(in: items, using: function process)\n'
        for key in ('completed','remaining'):
            body+='let '+key+' as List of Int be ['+', '.join(map(str,expected[key]))+']\n'
        body+='let failure_ok be when result.failure\n  is absent then\n    yield '+('true' if expected['failure'] is None else 'false')
        body+='\n  is present with failure then\n    yield '
        if expected['failure'] is None: body+='false\n'
        else:
            i,v=expected['failure']
            body+='failure.index.value is call size(of: ['+', '.join('0' for _ in range(i))+']) and failure.value is (Issue.Bad with '+str(v)+')\n'
        body=body.replace('call size(of: [])', 'call size(of: zero_items)')
        body='let zero_items as List of Int be []\n'+body
        body+='return failure_ok and result.completed is completed and result.remaining is remaining'
        cases.append(Case('batch_until_'+str(index),header+callback+function(body,effects=effects),rules=('R053',)))
    return cases
