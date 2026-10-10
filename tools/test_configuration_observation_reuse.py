"""Exact observation sharing preserves temporary peaks and namespace authority."""
import copy
from contextlib import contextmanager
import itertools
import os
from pathlib import Path
import re
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.inventory import Root
from configuration_host.macos_observations import Observations
from configuration_host.namespace_verify import verify_searches
from test_configuration_macho import FIXTURE, IDENTITY


class ObservationReuseTests(unittest.TestCase):
    def test_complete_maps_share_retained_rows_but_keep_temporary_peaks(self):
        budget = Budget()
        pool = Observations(budget)
        raw = FIXTURE['tapi']['trace'].encode()
        original = pool.retain(raw)
        before = budget.retained, budget.records
        changed_pid = re.sub(rb'dyld\[[0-9]+\]', b'dyld[2]', raw)
        self.assertIs(pool.retain(changed_pid), original)
        self.assertEqual((budget.retained, budget.records), before)
        self.assertGreater(budget.record_peak, budget.records)
        peak = budget.record_peak
        for _ in range(20):
            pool.compare(raw, original)
        self.assertEqual((budget.retained, budget.records), before)
        self.assertEqual(budget.record_peak, peak)
        self.assertGreater(budget.compared, 0)

    def test_uuid_path_image_order_process_order_and_delay_are_distinct(self):
        lines = [f'dyld[1]: <{IDENTITY}> /bin/a\n', f'dyld[1]: <{IDENTITY}> /lib/b\n']
        first = ''.join(lines).encode()
        variants = [first.replace(b'/lib/b', b'/lib/c'),
                    first.replace(IDENTITY.encode(), b'00000000-0000-0000-0000-000000000000'),
                    ''.join(reversed(lines)).encode(),
                    first + b'dyld[1]: move loaded to delayed: b\n',
                    first + f'dyld[2]: <{IDENTITY}> /bin/c\n'.encode(),
                    f'dyld[2]: <{IDENTITY}> /bin/c\n'.encode() + first]
        budget = Budget(); pool = Observations(budget); original = pool.retain(first)
        for raw in variants:
            retained, records = budget.retained, budget.records
            with self.assertRaisesRegex(CaptureError, 'image map changed'):
                pool.compare(raw, original)
            self.assertEqual((budget.retained, budget.records), (retained, records))
            self.assertIsNot(pool.retain(raw), original)
        self.assertEqual(len(pool.values), 1 + len(variants))

    def test_exact_and_short_live_record_limit_preserve_duplicate_overlap(self):
        raw = FIXTURE['tapi']['trace'].encode()
        budget = Budget(); pool = Observations(budget)
        pool.retain(raw); pool.retain(raw)
        exact = Budget(Limits(records=budget.record_peak)); pool = Observations(exact)
        pool.retain(raw); pool.retain(raw)
        self.assertEqual(exact.record_peak, budget.record_peak)
        short = Budget(Limits(records=budget.record_peak - 1)); pool = Observations(short)
        pool.retain(raw)
        with self.assertRaisesRegex(CaptureError, 'record limit'):
            pool.retain(raw)


class GroupedNamespaceTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.folder = Path(self.temporary.name)
        (self.folder / 'lib').mkdir()
        (self.folder / 'other').mkdir()
        for name in ('libA.a', 'libA.B.a', 'libA.B.C.dylib', 'libAB.a', 'plain', 'libA.'):
            (self.folder / 'lib' / name).write_bytes(name.encode())
        (self.folder / 'lib/Kit.framework').mkdir()

    def capture(self, root):
        for query in ({'file':'plain'}, {'file':'libA.B.a'}, {'library':'A'},
                      {'library':'A.B'}, {'library':'A.B.C'}, {'library':'Missing'},
                      {'framework':'Kit'}, {'framework':'Missing'}):
            root.capture_search('lib', query)
        root.capture_search('other', {'file':'absent'})
        root.capture_search('missing/deep', {'file':'absent'})

    def test_one_scan_per_present_directory_and_exact_overlapping_matches(self):
        with Root(self.folder) as root:
            self.capture(root)
            before = copy.deepcopy(root.searches)
            retained, records = root.budget.retained, root.budget.records
            scan = os.scandir
            with patch('os.scandir', wraps=scan) as observed:
                root.verify(False)
            self.assertEqual(observed.call_count, 2)
            self.assertEqual(root.searches, before)
            self.assertEqual((root.budget.retained, root.budget.records), (retained, records))
            self.assertEqual(root.searches[('lib','library','A.B')]['candidates'],
                             ['lib/libA.B.C.dylib','lib/libA.B.a'])
            self.assertNotIn('lib/libA.', root.searches[('lib','library','A')]['candidates'])

    def test_each_added_candidate_and_missing_component_rejects(self):
        for name, directory in [('libA.B.Z.a',False), ('libMissing.a',False),
                                ('Missing.framework',True)]:
            with Root(self.folder) as root:
                self.capture(root)
                selected = self.folder / 'lib' / name
                selected.mkdir() if directory else selected.write_bytes(b'new')
                with self.assertRaisesRegex(CaptureError, 'namespace changed'):
                    verify_searches(root)
                selected.rmdir() if directory else selected.unlink()
        with Root(self.folder) as root:
            self.capture(root)
            (self.folder / 'missing').mkdir()
            with self.assertRaisesRegex(CaptureError, 'component appeared'):
                verify_searches(root)

    def test_removed_candidate_and_replaced_directory_reject(self):
        with Root(self.folder) as root:
            self.capture(root)
            (self.folder / 'lib/plain').unlink()
            with self.assertRaisesRegex(CaptureError, 'namespace changed'):
                verify_searches(root)
        with Root(self.folder) as root:
            self.capture(root)
            (self.folder / 'other').rename(self.folder / 'old')
            (self.folder / 'other').mkdir()
            with self.assertRaisesRegex(CaptureError, 'directory changed'):
                verify_searches(root)

    def test_exact_and_one_byte_short_group_admission(self):
        with Root(self.folder) as root:
            self.capture(root)
            retained = root.budget.retained
            root.budget.peak = retained
            verify_searches(root)
            required = root.budget.peak
            root.budget.limits.metadata = required
            verify_searches(root)
            root.budget.limits.metadata = required - 1
            with self.assertRaisesRegex(CaptureError, 'metadata limit'):
                verify_searches(root)
            root.budget.limits.metadata = retained + 2048 + 1024 * len(root.searches) + 16 * 4096 - 1
            with patch('os.scandir', side_effect=AssertionError('scanned')):
                with self.assertRaisesRegex(CaptureError, 'metadata limit'):
                    verify_searches(root)
            self.assertEqual(root.budget.retained, retained)

    def test_many_exact_queries_have_one_scan_and_bounded_work(self):
        with Root(self.folder) as root:
            for index in range(100):
                root.capture_search('lib', {'file':f'absent-{index}'})
            before = root.budget.compared
            with patch('os.scandir', wraps=os.scandir) as observed:
                verify_searches(root)
            self.assertEqual(observed.call_count, 1)
            self.assertLess(root.budget.compared - before, 10_000)

    def test_exact_query_work_counts_scanned_names_and_active_hashes(self):
        with Root(self.folder) as root:
            values = ('missing-one','missing-two','missing-three')
            for value in values:
                root.capture_search('lib', {'file':value})
            expected = sum(64 + len('lib') + len(value) for value in values)
            expected += sum(1 + 2 * len(os.fsencode(entry.name)) for entry in (self.folder/'lib').iterdir())
            before = root.budget.compared
            verify_searches(root)
            self.assertEqual(root.budget.compared - before, expected)

    def test_unrelated_non_utf8_entry_is_ignored_and_matched_candidate_rejects(self):
        with Root(self.folder) as root:
            root.capture_search('lib', {'library':'A'})
            scan = os.scandir
            for raw, matches in [(b'lib\xff.a',False), (b'libA.\xff',True)]:
                @contextmanager
                def entries(descriptor):
                    with scan(descriptor) as real:
                        yield itertools.chain(real, (SimpleNamespace(name=os.fsdecode(raw)),))
                with patch('os.scandir', entries):
                    if matches:
                        with self.assertRaisesRegex(CaptureError, 'UTF-8'):
                            verify_searches(root)
                    else:
                        verify_searches(root)


if __name__ == '__main__':
    unittest.main()
