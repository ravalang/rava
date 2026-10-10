"""Semantic oracle selftests use independently tabulated boundary answers."""
from datetime import datetime
from decimal import Decimal, ROUND_HALF_EVEN, ROUND_DOWN, ROUND_FLOOR, ROUND_CEILING, localcontext
from fractions import Fraction
import math
import unittest
from m05_oracles import *


class OracleTests(unittest.TestCase):
    def test_duration_all_units_and_large(self):
        self.assertEqual(duration(1,'week'),604800000000000)
        for unit,scale in UNITS.items():
            self.assertEqual(duration(10**100,unit+'s'),10**100*scale)
        with self.assertRaises(ValueError): duration(-1,'second')
        self.assertEqual(elapsed(-10**100,10**100),2*10**100)
        self.assertEqual(elapsed(1,1),0)
        with self.assertRaisesRegex(ValueError,'NegativeDuration'): elapsed(1,0)

    def test_round_sign_and_ties(self):
        self.assertEqual([rounded(Fraction(x),0,'NearestTiesEven') for x in ('-2.5','-1.5','-0.5','0.5','1.5','2.5')],[-2,-2,0,0,2,2])
        for value in ('-12.345','-1.005','0','1.005','99999.999'):
            for places in (0,1,2,5):
                for mode,decimal_mode in zip(MODES,(ROUND_DOWN,ROUND_FLOOR,ROUND_CEILING,ROUND_HALF_EVEN)):
                    expected=Decimal(value).quantize(Decimal(1).scaleb(-places),rounding=decimal_mode)
                    self.assertEqual(rounded(Fraction(value),places,mode),Fraction(expected))
        self.assertEqual(rounded(Fraction(-1,3),2,'Floor'),Fraction(-34,100))
        self.assertEqual(rounded(Fraction(1,3),2,'Ceiling'),Fraction(34,100))

    def test_decimal_exact(self):
        for value in (Fraction(0),Fraction(1,2**1075),Fraction(-1001,1000),Fraction(10**300,1)):
            self.assertEqual(Fraction(decimal_literal(value)),value)
        with self.assertRaises(ValueError): decimal_literal(Fraction(1,3))

    def test_approximation(self):
        self.assertEqual(approximate(Fraction(1)+Fraction(1,2**53)),1.0)
        self.assertEqual(approximate(Fraction(1)+Fraction(3,2**53)),1.0+2**-51)
        self.assertEqual(approximate(Fraction(1,2**1075)),0.0)
        with self.assertRaisesRegex(ValueError,'Overflow'): approximate(Fraction(10**400))
        self.assertFalse(absolute_equal(float('nan'),0.0,Fraction(1)))
        self.assertTrue(absolute_equal(0.0,0.25,Fraction(1,4)))
        self.assertFalse(absolute_equal(0.0,0.25,Fraction(1,8)))

    def test_series_half_open_and_duplicates(self):
        events=[Event(1,1,'b'),Event(0,0,'a'),Event(1,0,'c'),Event(2,0,'d')]
        self.assertEqual([e.value for e in series(events)],['a','c','b','d'])
        self.assertEqual([e.value for e in window(events,1,2)],['c','b'])
        self.assertEqual(recent(events,1,2),window(events,1,2))
        self.assertEqual(window(events,1,1),[])
        with self.assertRaisesRegex(ValueError,'ReversedBounds'): window(events,2,1)
        with self.assertRaisesRegex(ValueError,'DuplicateEventKey'): series(events+[Event(1,0,'other')])

    def test_batch_order_and_suffix(self):
        values=[(True,2),(False,'a'),(True,3),(False,'b')]
        self.assertEqual(collect(values),(False,[(1,'a'),(3,'b')]))
        self.assertEqual(partition(values),{'perfect':[(0,2),(2,3)],'imperfect':[(1,'a'),(3,'b')]})
        self.assertEqual(collect([]),(True,[]))
        visits=[]
        def callback(x):
            visits.append(x)
            return (x>=0,x*2 if x>=0 else 'bad')
        self.assertEqual(until_imperfect([1,2,-1,4],callback),dict(completed=[2,4],failure=(2,'bad'),remaining=[4]))
        self.assertEqual(visits,[1,2,-1])

    def test_civil_edges(self):
        for values in ((1900,2,29),(2024,4,31),(2016,12,31,23,59,60)):
            with self.assertRaises(ValueError): civil(*values)
        self.assertEqual(civil(2000,2,29)[0],datetime(2000,2,29))
        self.assertEqual(advance_months(datetime(2024,1,31),1,'clamp'),datetime(2024,2,29))
        self.assertEqual(advance_months(datetime(2024,2,29),12,'clamp'),datetime(2025,2,28))
        self.assertEqual(advance_months(datetime(2024,3,31),-1,'clamp'),datetime(2024,2,29))
        with self.assertRaisesRegex(ValueError,'MonthEnd'): advance_months(datetime(2024,1,31),1,'reject')
        with self.assertRaisesRegex(ValueError,'CalendarRange'): advance_months(datetime(1,1,1),-1,'clamp')


if __name__=='__main__': unittest.main()
