"""Independent boundary models for exact rounding, paths and temporal windows."""
from fractions import Fraction
from decimal import Decimal, localcontext, ROUND_HALF_EVEN, ROUND_FLOOR, ROUND_CEILING, ROUND_DOWN
import random
import unittest
from resource_review_oracle import (ROUNDING_MODES, UNITS, Event, rounded,
    number_output, decimal_literal, rounding_inputs, relative_path,
    make_series, window, recent, elapsed, shift_months)

class ExactRoundingTests(unittest.TestCase):
    def test_known_positive_and_negative_halfway_values(self):
        for value,want in [(Fraction(5,2),2),(Fraction(7,2),4),(-Fraction(5,2),-2),(-Fraction(7,2),-4)]:
            self.assertEqual(rounded(value,0,'NearestTiesEven'),Fraction(want))
        for mode,want in [('TowardZero',-2),('Floor',-3),('Ceiling',-2),('NearestTiesEven',-2)]:
            self.assertEqual(rounded(-Fraction(21,10),0,mode),want)

    def test_decimal_cross_check_on_generated_cases(self):
        modes={'TowardZero':ROUND_DOWN,'Floor':ROUND_FLOOR,'Ceiling':ROUND_CEILING,'NearestTiesEven':ROUND_HALF_EVEN}
        with localcontext() as context:
            context.prec=128
            for _,literal,value,places,mode,want in rounding_inputs(count=2048):
                decimal=Decimal(literal).quantize(Decimal(1).scaleb(-places),rounding=modes[mode])
                self.assertEqual(Fraction(decimal),want,(literal,places,mode))

    def test_fixed_points_monotonicity_and_error_bound(self):
        rng=random.Random(403)
        for _ in range(1024):
            value=Fraction(rng.randrange(-100000,100000),rng.randrange(1,10000))
            places=rng.randrange(0,6)
            for mode in ROUNDING_MODES:
                result=rounded(value,places,mode)
                self.assertEqual(rounded(result,places,mode),result)
                self.assertLessEqual(abs(result-value),Fraction(1,10**places))
                self.assertLessEqual(result,rounded(value+Fraction(1,100),places,mode))

    def test_literal_and_output_do_not_use_floating_point(self):
        for places in [0,1,2,38,100]:
            for numerator in [0,1,-1,10**100+1,-(10**100+1)]:
                literal=decimal_literal(numerator,places)
                self.assertEqual(Fraction(literal),Fraction(numerator,10**places))
        self.assertEqual(number_output(Fraction(1,10)),'0.1')
        self.assertEqual(number_output(Fraction(-1,3)),'-1/3')
        self.assertEqual(number_output(Fraction(-9,4)),'-2.25')
        self.assertEqual(number_output(Fraction(42,1)),'42')

class PathContractTests(unittest.TestCase):
    def test_required_rejections(self):
        for raw in ['', '.', './', '/', '/absolute', '..', '../outside', 'a/../b', 'a/../../b', './..', 'a\0b', 'a\\b']:
            self.assertIsNone(relative_path(raw),repr(raw))

    def test_normalization_and_unicode(self):
        for raw,want in [('a','a'),('./a','a'),('a/./b','a/b'),('a//b','a/b'),('café/😀','café/😀'),('.../x','.../x'),('a..b','a..b')]:
            self.assertEqual(relative_path(raw),want)
            self.assertEqual(relative_path(want),want)

    def test_parent_component_rejection_is_position_independent(self):
        for before in range(16):
            for after in range(16):
                raw='/'.join(['part']*before+['..']+['tail']*after)
                self.assertIsNone(relative_path(raw))

class TemporalContractTests(unittest.TestCase):
    def test_units_and_arbitrary_precision(self):
        self.assertEqual(UNITS['day'],24*UNITS['hour'])
        self.assertEqual(UNITS['week'],7*UNITS['day'])
        self.assertEqual(elapsed(-(10**100),10**100),2*10**100)
        with self.assertRaises(ValueError):elapsed(1,0)

    def test_sort_sequence_and_duplicate_keys(self):
        events=[Event(10**100,2,1),Event(-10**100,0,2),Event(10**100,1,3)]
        self.assertEqual([e.value for e in make_series(events)],[2,3,1])
        with self.assertRaisesRegex(ValueError,'DuplicateEventKey'):
            make_series(events+[Event(10**100,1,4)])

    def test_window_boundaries_empty_and_recent(self):
        events=make_series(Event(i,0,i) for i in range(-100,101))
        for start in range(-102,103):
            self.assertEqual(window(events,start,start),())
            for width in [1,7,29,300]:
                result=window(events,start,start+width)
                self.assertEqual(result,recent(events,width,start+width))
                self.assertEqual(tuple(e.value for e in result),tuple(i for i in range(-100,101) if start<=i<start+width))
        with self.assertRaisesRegex(ValueError,'ReversedBounds'):window(events,1,0)

    def test_civil_month_boundaries(self):
        self.assertEqual(shift_months(2024,1,31,1,True),(2024,2,29))
        self.assertEqual(shift_months(2023,1,31,1,True),(2023,2,28))
        self.assertEqual(shift_months(2000,2,29,12,True),(2001,2,28))
        self.assertEqual(shift_months(2024,3,31,-1,True),(2024,2,29))
        self.assertEqual(shift_months(2024,1,15,-13,False),(2022,12,15))
        with self.assertRaises(ValueError):shift_months(2024,1,31,1,False)
        with self.assertRaises(ValueError):shift_months(2023,2,29,1,True)

if __name__=='__main__':unittest.main()
