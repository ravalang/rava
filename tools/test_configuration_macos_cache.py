"""Shared cache namespace, active identity and complete exact query receipts."""
from pathlib import Path
import ctypes
import os
from unittest.mock import patch
import struct
import tempfile
import unittest
import uuid
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.inventory import Root
from configuration_host.macos_cache import BASE, DIRECTORY, ActiveCache, CacheFamily, family_name, header_uuid, query_names

IDENTITY = 'EA2C265E-297C-39C2-8646-7D8A2DFF648A'


def header(identity=IDENTITY):
    raw = bytearray(4096)
    raw[:16] = b'dyld_v1  arm64e\0'
    struct.pack_into('<II', raw, 16, 104, 1)
    raw[88:104] = uuid.UUID(identity).bytes
    return bytes(raw)


class Active:
    value = IDENTITY
    def identity(self): return self.value
    def contains(self, name): return name == '/usr/lib/libSystem.B.dylib'
    def canonical(self, name): return name if self.contains(name) else None


class CacheTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.base = Path(self.temporary.name)
        self.directory = self.base / DIRECTORY
        self.directory.mkdir(parents=True)
        (self.directory / BASE).write_bytes(header())
        (self.directory / (BASE+'.01')).write_bytes(b'subcache')
        (self.directory / (BASE+'.map')).write_bytes(b'map')
        self.root = Root(self.base)
        self.addCleanup(self.temporary.cleanup)
        self.addCleanup(self.root.close)

    def test_complete_query_universe_and_pinned_member_set(self):
        family = CacheFamily(self.root, Active())
        searches = family.searches()
        self.assertEqual(len(searches), 399)
        self.assertEqual(list(query_names()), sorted(set(query_names())))
        self.assertEqual(sum(bool(row['candidates']) for row in searches), 3)
        self.assertTrue(all(family_name(row['query']['file']) for row in searches))
        self.assertEqual(family.identity, IDENTITY)
        self.assertTrue(family.contains('/usr/lib/libSystem.B.dylib'))
        self.assertFalse(family.contains('/usr/lib/missing.dylib'))
        family.verify()
        self.assertEqual(len(self.root.files), 3)
        self.assertEqual(self.root.searches, {})

    def test_canonical_mapping_requires_membership_stability_and_uuid(self):
        active = Active(); family = CacheFamily(self.root, active)
        name = '/usr/lib/libSystem.B.dylib'
        self.assertEqual(family.canonical(name), name)
        self.assertIsNone(family.canonical('/absent'))
        for bad in (None, '', 'relative', '/a/../b', '/a\x01', 42):
            active.canonical = lambda _, value=bad: value
            with self.assertRaises(CaptureError): family.canonical(name)
        active.canonical = lambda value: '/other' if value == name else name
        with self.assertRaisesRegex(CaptureError, 'stable'): family.canonical(name)
        def changing(value):
            active.value = '00000000-0000-0000-0000-000000000001'
            return value
        active.canonical = changing
        with self.assertRaisesRegex(CaptureError, 'changed'): family.canonical(name)

    def test_os_canonical_string_reader_has_an_exact_output_bound(self):
        active = ActiveCache.__new__(ActiveCache)
        for raw, expected in [(b'/lib/example', '/lib/example'), (b'/' + b'x'*4095, '/'+'x'*4095)]:
            buffer = ctypes.create_string_buffer(raw)
            active._canonical = lambda _: ctypes.addressof(buffer)
            self.assertEqual(active.canonical('/selected'), expected)
        active._canonical = lambda _: None
        self.assertIsNone(active.canonical('/selected'))
        for raw in (b'/' + b'x'*4096, b'relative', b'/\xff'):
            buffer = ctypes.create_string_buffer(raw)
            active._canonical = lambda _: ctypes.addressof(buffer)
            with self.assertRaises(CaptureError): active.canonical('/selected')

    def test_unchanged_directory_reuses_membership_and_changed_revision_rescans(self):
        with patch('configuration_host.macos_cache.os.scandir',wraps=os.scandir) as scans:
            family = CacheFamily(self.root,Active())
            self.assertEqual(scans.call_count,1)
            previous = family._directory_revision
            before = self.root.budget.compared
            family.verify(); family.verify()
            self.assertEqual(scans.call_count,1)
            self.assertEqual(self.root.budget.compared-before,
                             2*sum(len(name.encode()) for name in family.members))
            (self.directory/'unrelated').write_bytes(b'new')
            family.verify()
            self.assertEqual(scans.call_count,2)
            self.assertNotEqual(family._directory_revision,previous)
            family.verify()
            self.assertEqual(scans.call_count,2)

    def test_member_revision_and_mid_check_directory_mutation_invalidate_reuse(self):
        family = CacheFamily(self.root,Active())
        previous = family._directory_revision
        (self.directory/(BASE+'.01')).write_bytes(b'changed')
        with patch('configuration_host.macos_cache.os.scandir',wraps=os.scandir) as scans:
            with self.assertRaisesRegex(CaptureError,'revision'): family.verify()
            self.assertEqual(scans.call_count,0)
        self.assertEqual(family._directory_revision,previous)

    def test_mutation_during_reuse_preserves_previous_complete_observation(self):
        family = CacheFamily(self.root,Active()); previous = family._directory_revision
        original = os.stat; changed = False
        def mutation(name,*args,**kwargs):
            nonlocal changed
            value = original(name,*args,**kwargs)
            if name == BASE and kwargs.get('dir_fd') is not None and not changed:
                changed = True
                (self.directory/'unrelated').write_bytes(b'new')
            return value
        with patch('configuration_host.macos_cache.os.stat',side_effect=mutation):
            with self.assertRaisesRegex(CaptureError,'directory changed'): family.verify()
        self.assertEqual(family._directory_revision,previous)

    def test_new_invalid_suffix_and_removed_member_force_complete_scan(self):
        family = CacheFamily(self.root,Active()); previous = family._directory_revision
        invalid = self.directory/(BASE+'.unsupported'); invalid.write_bytes(b'new')
        with self.assertRaisesRegex(CaptureError,'unsupported member'): family.verify()
        self.assertEqual(family._directory_revision,previous)
        invalid.unlink(); (self.directory/(BASE+'.map')).unlink()
        with self.assertRaisesRegex(CaptureError,'membership'): family.verify()
        self.assertEqual(family._directory_revision,previous)

    def test_active_and_disk_uuid_must_agree(self):
        active = Active(); active.value = '00000000-0000-0000-0000-000000000001'
        with self.assertRaisesRegex(CaptureError, 'UUID'):
            CacheFamily(self.root, active)

    def test_active_uuid_change_invalidates_replay(self):
        active = Active(); family = CacheFamily(self.root, active)
        active.value = '00000000-0000-0000-0000-000000000001'
        with self.assertRaisesRegex(CaptureError, 'active shared cache changed'):
            family.verify()

    def test_new_supported_member_invalidates_retained_absence(self):
        family = CacheFamily(self.root, Active())
        (self.directory / (BASE+'.02.dylddata')).write_bytes(b'new')
        with self.assertRaisesRegex(CaptureError, 'membership'):
            family.verify()

    def test_revision_change_and_replaced_directory_fail(self):
        family = CacheFamily(self.root, Active())
        (self.directory / (BASE+'.01')).write_bytes(b'changed')
        with self.assertRaisesRegex(CaptureError, 'revision'):
            family.verify()
        self.directory.rename(self.directory.with_name('old'))
        self.directory.mkdir()
        with self.assertRaisesRegex(CaptureError, 'directory identity'):
            family.verify()

    def test_missing_base_unsupported_suffix_and_symlink_fail(self):
        base = self.directory / BASE
        original = base.read_bytes(); base.unlink()
        with self.assertRaisesRegex(CaptureError, 'base file is absent'):
            CacheFamily(self.root, Active())
        base.write_bytes(original)
        unexpected = self.directory / (BASE+'.100')
        unexpected.write_bytes(b'unsupported')
        with self.assertRaisesRegex(CaptureError, 'unsupported member'):
            CacheFamily(self.root, Active())
        unexpected.unlink()
        alias = self.directory / (BASE+'.02'); alias.symlink_to(BASE)
        with self.assertRaisesRegex(CaptureError, 'regular files'):
            CacheFamily(self.root, Active())

    def test_header_layout_magic_mapping_and_uuid_are_checked(self):
        valid = header()
        bad_offset = bytearray(valid); struct.pack_into('<I', bad_offset, 16, 64)
        bad_count = bytearray(valid); struct.pack_into('<I', bad_count, 20, 4097)
        for bad, length in [(valid[:103],4096),(b'X'+valid[1:],4096),(bad_offset,4096),
                            (bad_count,4096),(valid,105),(header('00000000-0000-0000-0000-000000000000'),4096)]:
            with self.assertRaises(CaptureError): header_uuid(bad,length)

    def test_exact_peak_and_one_byte_short(self):
        def capture(limit):
            budget = Budget(Limits(metadata=limit))
            with Root(self.base,budget) as root:
                family = CacheFamily(root,Active())
                rows = family.searches(); family.verify()
                self.assertEqual(len(rows),399)
                return budget.peak
        peak = capture(64*1024*1024)
        self.assertEqual(capture(peak),peak)
        with self.assertRaisesRegex(CaptureError,'metadata'):
            capture(peak-1)


if __name__ == '__main__': unittest.main()
