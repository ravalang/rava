"""Actual Apple inspector/loader output and precise malformed boundaries."""
import json
from pathlib import Path
import re
import unittest
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.macho import inspect, loader_trace

FIXTURE = json.loads((Path(__file__).parent / 'fixtures/configuration-host/macos-macho.json').read_text())['images']
IDENTITY = '4FDC9AA6-B344-37FE-B8C6-A4C94A038F57'


class MachTests(unittest.TestCase):
    def test_actual_selected_images_keep_architecture_uuid_and_attributes(self):
        rows = {name: inspect(row['inspection'].encode(), Budget(), row['path'])
                for name, row in FIXTURE.items() if 'inspection' in row}
        self.assertEqual(rows['clang'].architecture, 'arm64')
        self.assertEqual(rows['system'].architecture, 'arm64e')
        self.assertEqual(rows['dyld'].dependencies, ())
        self.assertEqual(rows['system'].uuid, IDENTITY)
        self.assertEqual(rows['linker'].rpaths, ('@executable_path/../lib/',))
        self.assertIn('weak-link', {a for d in rows['foundation'].dependencies for a in d.attributes})
        self.assertIn('delay-init', {a for d in rows['foundation'].dependencies for a in d.attributes})

    def test_complete_dependency_attributes_preserve_declared_order(self):
        row = FIXTURE['clang']
        raw = row['inspection']
        needle = next(line for line in raw.splitlines() if '/usr/lib/libz.1.dylib' in line)
        for attrs in ('upward', 'lazy-load', 'weak-lazy-load', 'upward delay-init',
                      'upward weak-link', 'upward delay-init weak-link', 'delay-init weak-link'):
            changed = raw.replace(needle, '        '+attrs+' /usr/lib/libz.1.dylib')
            info = inspect(changed.encode(), Budget(), row['path'])
            self.assertEqual(next(d.attributes for d in info.dependencies if d.path == '/usr/lib/libz.1.dylib'), tuple(attrs.split()))
        for attrs in ('upward upward', 'weak-link, delay-init', 'unknown-load'):
            with self.assertRaisesRegex(CaptureError, 'attributes'):
                inspect(raw.replace(needle, '        '+attrs+' /usr/lib/libz.1.dylib').encode(), Budget(), row['path'])

    def test_selected_path_and_slice_are_exact(self):
        row = FIXTURE['dyld']
        for path, arch in [('/usr/lib/other', 'arm64e'), (row['path'], 'arm64')]:
            with self.assertRaisesRegex(CaptureError, 'selection'):
                inspect(row['inspection'].encode(), Budget(), path, arch)

    def test_unknown_attributes_architecture_platform_and_uuid_fail(self):
        row = FIXTURE['foundation']; raw = row['inspection']
        for bad in (raw.replace('re-export', 'future-load'), raw.replace('[arm64e]', '[x86_64]'),
                    raw.replace('zippered(macOS/Catalyst)', 'iOS'), raw.replace('4317F7C6-', 'XXXXXXXX-'),
                    raw.replace('-linked_dylibs:', '-unknown:'), raw + '\n-rpaths:\n-rpaths:\n',
                    raw.replace('/usr/lib/libz.1.dylib', 'relative/lib.dylib')):
            with self.subTest(bad=bad[:100]), self.assertRaises(CaptureError):
                inspect(bad.encode(), Budget(), row['path'])

    def test_empty_truncated_repeated_and_oversized_observations_fail(self):
        row = FIXTURE['clang']; raw = row['inspection']
        dep = next(line for line in raw.splitlines() if '/usr/lib/libz.1.dylib' in line)
        for bad in (' ', '\n', raw[:raw.index('-uuid:')], raw.replace(dep, dep+'\n'+dep),
                    raw.replace('@loader_path/../lib', '@loader_path/../lib\n@loader_path/../lib'),
                    raw.replace(dep.strip(), '/'+'x'*4096), '\n'*65536,
                    raw.replace('macOS', 'mac\x00OS')):
            with self.assertRaises(CaptureError): inspect(bad.encode(), Budget(), row['path'])
        with self.assertRaises(CaptureError): inspect(b'\xff', Budget(), row['path'])

    def test_actual_process_maps_retain_image_order_and_delayed_identity(self):
        for name in ('clang', 'linker', 'tapi', 'inspector'):
            raw = FIXTURE[name]['trace'].encode()
            trace = loader_trace(raw, Budget())
            self.assertEqual(len(trace), 1)
            self.assertEqual(trace[0].images[0].path, FIXTURE[name]['trace_arguments'][0])
            changed = re.sub(rb'dyld\[[0-9]+\]', b'dyld[1]', raw)
            self.assertEqual(trace, loader_trace(changed, Budget()))
        self.assertEqual(len(loader_trace(FIXTURE['linker']['trace'].encode(), Budget())[0].delayed), 157)

    def test_separate_processes_retain_context_and_order(self):
        raw = f'dyld[1]: <{IDENTITY}> /first\ndyld[2]: <{IDENTITY}> /second\n'.encode()
        trace = loader_trace(raw, Budget())
        self.assertEqual([process.images[0].path for process in trace], ['/first', '/second'])

    def test_malformed_duplicate_and_ambiguous_delayed_rows_fail(self):
        image = f'dyld[1]: <{IDENTITY}> /lib/a\n'
        delayed = 'dyld[1]: move loaded to delayed: a\n'
        for bad in (image*2, delayed+image, image+delayed*2,
                    image+image.replace('/lib/a','/other/a')+delayed,
                    image+'dyld[1]: unknown state\n', image.replace('dyld[1]:','dyld:'),
                    image.replace('dyld[1]', 'dyld[4294967296]'), image.replace('4FDC9AA6','bad-uuid'),
                    image.replace('/lib/a','relative'), 'ordinary output\n', '\n'):
            with self.subTest(bad=bad), self.assertRaises(CaptureError): loader_trace(bad.encode(), Budget())

    def test_exact_metadata_peak_and_one_byte_short(self):
        row = FIXTURE['foundation']
        for parse in (lambda b: inspect(row['inspection'].encode(), b, row['path']),
                      lambda b: loader_trace(FIXTURE['linker']['trace'].encode(), b)):
            budget = Budget(); expected = parse(budget)
            self.assertEqual(parse(Budget(Limits(metadata=budget.peak))), expected)
            with self.assertRaisesRegex(CaptureError, 'metadata'):
                parse(Budget(Limits(metadata=budget.peak-1)))


if __name__ == '__main__':
    unittest.main()
