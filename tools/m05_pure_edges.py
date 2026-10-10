"""Additional pure boundary cases; exact values remain independent of the engine."""
from __future__ import annotations
from fractions import Fraction
from dataclasses import replace
from m05_cases import Case, function, string, outcome_bool
from m05_oracles import MODES, decimal_literal, rounded
from m05_temporal import natural, unwrap, instant, context


def pure_edge_cases():
    cases=[]
    def add(name,body,rules=('R050','R051')):
        cases.append(Case('pure_edge_'+name,function(body),rules=rules))
    for index,value in enumerate((0,1,2**63-1,2**63,2**64-1,2**64,10**100)):
        body='let n be '+natural(value)+'\n'
        body+='return call duration(nanoseconds: n) is '+str(value)+' nanoseconds'
        add('duration_constructor_'+str(index),body)
        add('instant_order_'+str(index),'return '+instant(-value)+' <= '+instant(value))
    for index,(numerator,denominator) in enumerate(((1,3),(-1,3),(5,7),(-5,7),(10**40+1,3))):
        for mode in MODES:
            expected=decimal_literal(rounded(Fraction(numerator,denominator),2,mode))
            body=unwrap('value',str(numerator)+' / '+str(denominator))
            body+='return call round number(value: value, places: call size(of: [0, 0]), mode: RoundingMode.'+mode+') is '+expected
            add('fraction_round_'+str(index)+'_'+mode,body,('R009',))
    for index,(left,right) in enumerate((('0.1','0.2'),('1.0','0.00000000000000011102230246251565404236316680908203125'),('1.0e308','-1.0e308'))):
        expected=Fraction.from_float(float(Fraction(left))+float(Fraction(right)))
        body=unwrap('left','call approximate(value: '+left+')')+unwrap('right','call approximate(value: '+right+')')
        body+=unwrap('expected','call approximate(value: '+decimal_literal(expected)+')')
        body+=unwrap('zero','call approximate(value: 0.0)')
        body+='let result be call approximate add(left: left, right: right)\n'
        body+='return call approximately equal(left: result, right: expected, tolerance: zero)'
        add('float_add_'+str(index),body,('R009',))
    for size in (4096,16384,32768,65536):
        value='x'*(size-8)+'Olá🙂'
        # Check original String equality separately to identify bytebuffer expansion
        # faults without inspecting its opaque representation.
        add('string_control_'+str(size),'let value be '+string(value)+'\nreturn value is '+string(value),('R067',))
        body='let value be '+string(value)+'\nreturn '+outcome_bool('call decode utf8(from: call encode utf8(from: value))','value is '+string(value))
        add('utf8_large_'+str(size),body,('R067',))
    text=''.join(chr(i) for i in range(256))
    add('utf8_scalars','return '+outcome_bool('call decode utf8(from: call encode utf8(from: '+string(text)+'))','value is '+string(text)),('R067',))
    for index,(source,target) in enumerate((('./a','a'),('a/./b','a/b'),('a/b','a/b'))):
        body=unwrap('source','call path(value: '+string(source)+')')+unwrap('target','call path(value: '+string(target)+')')
        add('path_normalization_'+str(index),body+'return source is target',('R054',))
    body=unwrap('start','call civil time(value: "2024-01-31T23:59:59.999999999")')
    body+=unwrap('expected','call civil time(value: "2024-03-01T00:00:00")')
    body+='return '+outcome_bool('call calendar advance(from: start, by: CalendarPeriod { months: 1, days: 0, nanoseconds: 1 }, using: '+context(zone='UTC')+')','value is expected')
    add('calendar_month_before_nanos',body)
    # Distinguish overlap policies in source without exposing private offsets:
    # one elapsed hour from the earlier occurrence stays at 01:30, while one
    # elapsed hour from the later occurrence reaches 02:30.
    for policy,expected in (('Earlier','2024-11-03T01:30:00'),('Later','2024-11-03T02:30:00')):
        body=unwrap('start','call civil time(value: "2024-11-03T01:30:00")')
        body+=unwrap('expected','call civil time(value: '+string(expected)+')')
        body+='return '+outcome_bool('call calendar advance(from: start, by: CalendarPeriod { months: 0, days: 0, nanoseconds: 3600000000000 }, using: '+context(overlap=policy)+')','value is expected')
        add('overlap_elapsed_hour_'+policy,body)
    return [replace(case,elaboration='pure String baseline control') if case.name.startswith('pure_edge_string_control_') else case for case in cases]
