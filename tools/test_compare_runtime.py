import unittest
from compare_runtime import CORPUS,SAMPLES,decision

class RuntimeComparisonTests(unittest.TestCase):
    def cases(self):
        return [dict(id=n,variants={v:dict(median_ns=100_000_000 if v=='control' else 90_000_000,mad_ns=1000,samples=[dict(peak_rss_bytes=1_000_000)]*SAMPLES) for v in ['control','candidate']}) for n,_,_ in CORPUS]
    def test_fixed_runtime_criterion(self):
        rows=self.cases();self.assertTrue(decision(rows)['adopt'])
        tail=next(c for c in rows if c['id']=='tail-sum')['variants']['candidate'];tail['median_ns']=96_000_000
        self.assertFalse(decision(rows)['adopt']);tail['median_ns']=90_000_000;tail['mad_ns']=10_000_000
        self.assertFalse(decision(rows)['adopt'])
        rows=self.cases();rows[0]['variants']['candidate']['samples']=[]
        with self.assertRaises(ValueError):decision(rows)
        with self.assertRaises(ValueError):decision(rows[1:])
        rows=self.cases();rows[0]['variants']['candidate']['median_ns']=111_000_000
        self.assertFalse(decision(rows)['adopt'])
        rows=self.cases();rows[0]['variants']['candidate']['samples']=[dict(peak_rss_bytes=10_000_000)]*SAMPLES
        self.assertFalse(decision(rows)['adopt'])
