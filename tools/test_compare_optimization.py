import copy
import tempfile
from pathlib import Path
import subprocess
import unittest
from compare_optimization import CORPUS, SAMPLES, decision, order, wrapper

class ComparisonTests(unittest.TestCase):
    def cases(self, ratio=.90):
        phase = dict(median_ns=100_000_000, mad_ns=1_000,
                     samples=[dict(peak_rss_bytes=10_000_000)] * SAMPLES)
        cases = [dict(id=name, variants={level: {p: copy.deepcopy(phase) for p in ['build','execute']} for level in ['O0','O2']}) for name, _, _ in CORPUS]
        for case in cases: case['variants']['O2']['execute']['median_ns'] = int(phase['median_ns'] * ratio)
        return cases

    def test_fixed_decision_thresholds_and_missing_samples(self):
        self.assertTrue(decision(self.cases(.95))['adopt_O2'])
        self.assertFalse(decision(self.cases(.951))['adopt_O2'])
        for phase, field, value in [('execute','median_ns',120_000_000), ('execute','mad_ns',100_000_000), ('build','median_ns',351_000_000)]:
            cases=self.cases()
            for case in cases: case['variants']['O2'][phase][field]=value
            self.assertFalse(decision(cases)['adopt_O2'])
        cases=self.cases();cases[0]['variants']['O2']['execute']['samples']=[]
        with self.assertRaises(ValueError): decision(cases)
        with self.assertRaises(ValueError): decision(cases[1:])
        cases=self.cases()
        cases[0]['variants']['O2']['execute']['samples']=[dict(peak_rss_bytes=20_000_000)]*SAMPLES
        self.assertFalse(decision(cases)['adopt_O2'])

    def test_pair_order_alternates(self):
        self.assertEqual(order(0), list(reversed(order(1))))
        self.assertEqual(order(0), order(2))

    def test_wrapper_changes_only_ir_optimization_and_preserves_arguments(self):
        with tempfile.TemporaryDirectory(prefix='rava flag ') as folder:
            path=Path(folder)/'wrapper';wrapper(path,'/bin/echo','O2')
            result=subprocess.check_output([str(path),'-O0','-x','ir','-c','file with spaces.ll'],text=True)
            self.assertEqual(result.strip(), '-O2 -x ir -c file with spaces.ll')
            result=subprocess.check_output([str(path),'file with spaces.o','runtime.a'],text=True)
            self.assertEqual(result.strip(), 'file with spaces.o runtime.a')
