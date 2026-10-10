"""Selected GNU inspector and loader outputs, including truncated evidence."""
import json
from pathlib import Path
import unittest
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.elf import readelf, loader_list, loader_diagnostics

FIXTURE = json.loads((Path(__file__).parent / 'fixtures/configuration-host/linux-elf.json').read_text())

class ElfTests(unittest.TestCase):
    def test_actual_selected_inspection_outputs(self):
        rows = {name: readelf(row['readelf'].encode(), Budget()) for name, row in FIXTURE.items() if isinstance(row, dict)}
        self.assertEqual(rows['clang'].runpath, '$ORIGIN/../lib')
        self.assertEqual(rows['clang'].interpreter, '/lib/ld-linux-aarch64.so.1')
        self.assertEqual(rows['startup'].kind, 'REL')
        self.assertEqual(rows['loader'].needed, ())
        self.assertEqual(rows['libc'].needed, ('ld-linux-aarch64.so.1',))

    def test_truncated_and_repeated_tables_fail(self):
        raw = FIXTURE['clang']['readelf']
        null = next(line for line in raw.splitlines() if '(NULL)' in line)
        needed = next(line for line in raw.splitlines() if '(NEEDED)' in line)
        for malformed in (raw.replace(null, ''), raw.replace(null, null + '\n' + needed),
                          raw.replace(needed, ''), raw.replace(needed, needed + '\n' + needed),
                          raw.replace('Version:                           0x1', 'Version:                           0x1\n  Version: 0x1'),
                          raw.replace('AArch64', 'Advanced Micro Devices X86-64'),
                          raw.replace('(NEEDED)', '(FILTER)', 1),
                          raw.replace('Program Headers:', 'Unsupported headers:'),
                          raw.replace('Section to Segment mapping:', 'Unrecognized section:')):
            with self.subTest(malformed=malformed[-150:]), self.assertRaises(CaptureError):
                readelf(malformed.encode(), Budget())

    def test_actual_loader_maps_and_aslr_normalization(self):
        for name in ('clang', 'linker', 'inspector'):
            row = FIXTURE[name]
            raw = row['loader_list'].encode()
            mapped = loader_list(raw, Budget())
            self.assertTrue(any(value.name == 'libc.so.6' for value in mapped))
            import re
            self.assertEqual(mapped, loader_list(re.sub(rb'0x[0-9a-f]+', b'0x1', raw), Budget()))

    def test_loader_unresolved_duplicates_and_heading_fail(self):
        normal = b' liba.so => /lib/liba.so (0x1)\n'
        for raw in (b'liba.so => not found\n', normal * 2, normal + b' (0x2)\n',
                    b' (0x2)\n (0x3)\n' + normal, b'linux-vdso.so.1 (0x1)\n' * 2 + normal,
                    b'liba.so => relative/path (0x1)\n', normal + b'\n'):
            with self.subTest(raw=raw), self.assertRaises(CaptureError):
                loader_list(raw, Budget())

    def test_loader_policy_preserves_hardware_and_normalizes_only_addresses(self):
        raw = FIXTURE['loader']['diagnostics'].encode()
        parsed = loader_diagnostics(raw, Budget())
        self.assertEqual(dict(parsed)['dl_hwcap'], 0xefb3ffff)
        altered = raw.replace(b'auxv[0x0].a_val=', b'auxv[0x0].a_val=')
        import re
        altered = re.sub(rb'(auxv\[0x0\].a_val=)0x[0-9a-f]+', rb'\g<1>0x1', altered)
        self.assertEqual(parsed, loader_diagnostics(altered, Budget()))
        self.assertNotEqual(parsed, loader_diagnostics(raw.replace(b'dl_hwcap=0xefb3ffff',b'dl_hwcap=0x1'), Budget()))
        for malformed in (raw + b'dl_hwcap=0x1\n',raw.replace(b'auxv[0x0].a_type=0x21',b'auxv[0x0].a_type=0xffff'),
                          raw.replace(b'path.rtld="/lib/ld-linux-aarch64.so.1"',b'path.rtld=0x1'),
                          raw.replace(b'path.sysconfdir="/etc"',b'path.sysconfdir=0x1')):
            with self.assertRaises(CaptureError): loader_diagnostics(malformed,Budget())
        mapping = loader_list(FIXTURE['clang']['loader_list_canonical'].encode(),Budget())
        interpreter = next(row for row in mapping if row.requested_path)
        self.assertEqual(interpreter.name, 'ld-linux-aarch64.so.1')
        self.assertEqual(interpreter.requested_path, '/lib/ld-linux-aarch64.so.1')

    def test_exact_admission_and_one_short(self):
        for parse, raw in ((readelf, FIXTURE['clang']['readelf'].encode()),
                           (loader_list, FIXTURE['clang']['loader_list'].encode()),
                           (loader_diagnostics, FIXTURE['loader']['diagnostics'].encode())):
            budget = Budget(); expected = parse(raw, budget)
            self.assertEqual(parse(raw, Budget(Limits(metadata=budget.peak))), expected)
            with self.assertRaisesRegex(CaptureError, 'metadata'):
                parse(raw, Budget(Limits(metadata=budget.peak - 1)))

if __name__ == '__main__':
    unittest.main()
