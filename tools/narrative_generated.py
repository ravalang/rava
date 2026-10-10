"""Finite generated programs with independent mathematical expected values."""
from __future__ import annotations
from fractions import Fraction
import random
from typing import Tuple
from control_qualification import function
from narrative_cases import PROFILE, BOOL, query
from native_qualification import SourceCase, source_case
from functional_oracle import ListValue, PairValue, render


def literal(values):
    return '['+', '.join(str(value) for value in values)+']'


def generated_case(rng: random.Random, index: int) -> Tuple[SourceCase, str]:
    family=index % 7
    values=[rng.randrange(-7, 8) for _ in range(rng.randrange(0,17))]
    if family==0:
        threshold=rng.randrange(-5,6);factor=rng.randrange(-4,5);limit=rng.randrange(0,10)
        stages=['keep those where item >= '+str(threshold),
                'then transform each to item * '+str(factor)+' as amount',
                'then sort by amount ascending','then unique by amount','then take first '+str(limit)]
        selected=sorted(set(value*factor for value in values if value>=threshold))[:limit]
        source=function('let values as List of Int be '+literal(values)+'\nreturn '+query('values','item',*stages),'List of Int')
        expected=render(ListValue(tuple(selected)));name='query'
    elif family==1:
        choices=[rng.choice([True,False]) for _ in range(rng.randrange(0,19))]
        percentage=rng.choice(['0','12.5','25','33.333333333333333333333333333333333','50','66.666666666666666666666666666666666','75','100'])
        fraction=Fraction(percentage)/100;bound=rng.choice(['at least','at most','exactly','more than','fewer than'])
        k=sum(choices);n=len(choices);a=fraction.denominator*k;b=fraction.numerator*n
        comparison={'at least':a>=b,'at most':a<=b,'exactly':a==b,'more than':a>b,'fewer than':a<b}[bound]
        source=function('let values as List of Bool be ['+', '.join(BOOL(v) for v in choices)+']\nreturn '+bound+' '+percentage+'% of values as value satisfy value','Bool')
        expected=BOOL(bool(n) and comparison)+'\n';name='percentage'
    elif family==2:
        keys=[rng.randrange(0,5) for _ in values];pairs=list(zip(keys,values));groups=[]
        for key,value in pairs:
            existing=next((group for group in groups if group[0]==key),None)
            if existing is None:groups.append([key,[value]])
            else:existing[1].append(value)
        encoded='['+', '.join('('+str(key)+', '+str(value)+')' for key,value in pairs)+']'
        source=function('let values as List of (Pair of Int and Int) be '+encoded+'\nreturn '+query('values','item','then group by item.left as group','then transform each to (group.key, call size(of: group.items)) as count'),'List of (Pair of Int and Nat)')
        expected='['+', '.join('('+str(key)+', '+str(len(items))+')' for key,items in groups)+']\n';name='group'
    elif family==3:
        right=[rng.randrange(-4,5) for _ in range(rng.randrange(0,8))];outer=bool(rng.randrange(2));rows=[]
        for left_value in values:
            matches=[v for v in right if v==left_value]
            for value in matches:rows.append('('+str(left_value)+', '+('present('+str(value)+')' if outer else str(value))+')')
            if not matches and outer:rows.append('('+str(left_value)+', absent)')
        source=function('let lefts as List of Int be '+literal(values)+'\nlet rights as List of Int be '+literal(right)+'\nreturn '+query('lefts','left','then '+('left ' if outer else '')+'join with rights as right on left is right into pair'),'List of (Pair of Int and '+('(Option of Int)' if outer else 'Int')+')')
        expected='['+', '.join(rows)+']\n';name='left_join' if outer else 'join'
    elif family==4:
        right=[rng.randrange(-5,6) for _ in range(rng.randrange(0,12))];mode=rng.randrange(3)
        operation=['combined sets(left: lefts, right: rights)','shared values(left: lefts, right: rights)','excluding values(from: lefts, in: rights)'][mode]
        result=[set(values)|set(right),set(values)&set(right),set(values)-set(right)][mode]
        source=function('let lefts be a set of Int with '+literal(values)+'\nlet rights be a set of Int with '+literal(right)+'\nreturn call ordered values(in: call '+operation+')','List of Int')
        expected=render(ListValue(tuple(sorted(result))));name='sets'
    elif family==5:
        entries=[(rng.randrange(-3,4),value) for value in values];result={}
        for key,value in entries:result[key]=value
        source=function('let table be a dictionary of Int to Int with {'+', '.join(str(key)+': '+str(value) for key,value in entries)+'}\nreturn call ordered entries(in: table)','List of (Pair of Int and Int)')
        expected=render(ListValue(tuple(PairValue(key,value) for key,value in sorted(result.items()))));name='dictionary'
    else:
        threshold=rng.randrange(-5,6);subject=rng.randrange(-7,8)
        source='rule accepted for Int =\n  it >= '+str(threshold)+'\n'+function('let review be '+str(subject)+' should satisfy accepted\nreturn (review.value, call size(of: review.concerns))','Pair of Int and Nat')
        expected='('+str(subject)+', '+str(int(subject<threshold))+')\n';name='assessment'
    return source_case('generated_'+name+'_'+str(index).zfill(4),source,profile=PROFILE,output=expected,rules=('R032','R037','R039','R040','R041','R042')),name
