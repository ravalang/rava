from pathlib import Path
import tempfile
import unittest
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.inventory import Root
from configuration_host.linux_paths import resolve_absolute, captured_bytes

class LinuxPathsTests(unittest.TestCase):
    def test_alias_before_parent_preserves_filesystem_meaning(self):
        with tempfile.TemporaryDirectory() as directory:
            p = Path(directory)
            (p/'actual/inner').mkdir(parents=True); (p/'actual/value').write_bytes(b'right')
            (p/'value').write_bytes(b'wrong'); (p/'alias').symlink_to('actual/inner')
            (p/'nested').symlink_to('alias/../value')
            with Root(p) as root:
                self.assertEqual(resolve_absolute(root, str(p/'alias/../value')), ('actual/value', 'file'))
                self.assertEqual(resolve_absolute(root, str(p/'nested')), ('actual/value', 'file'))
                root.capture_file('actual/value')
                self.assertEqual(root.aliases['nested']['target'], 'actual/value')
                root.verify()
                with captured_bytes(root, 'actual/value', 10) as raw: self.assertEqual(raw, b'right')

    def test_escape_cycle_and_changed_alias_are_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            p=Path(directory); (p/'value').write_bytes(b'yes'); (p/'a').symlink_to('b'); (p/'b').symlink_to('a')
            with Root(p) as root:
                for value in (str(p/'../outside'), str(p/'a'), str(p/'value/../value')):
                    with self.assertRaises(CaptureError): resolve_absolute(root, value)
                (p/'ok').symlink_to('value'); resolve_absolute(root, str(p/'ok'))
                (p/'ok').unlink(); (p/'ok').symlink_to('value')
                with self.assertRaisesRegex(CaptureError, 'changed'): root.verify(False)

    def test_prefix_and_exact_full_read_limits(self):
        with tempfile.TemporaryDirectory() as directory:
            p=Path(directory); (p/'file').write_bytes(b'abcdefghij')
            with Root(p) as root:
                with captured_bytes(root, 'file', 8, prefix=True) as raw: self.assertEqual(raw, b'abcdefgh')
                with self.assertRaisesRegex(CaptureError, 'bounded reader'):
                    with captured_bytes(root, 'file', 9): pass
                with captured_bytes(root, 'file', 10) as raw: self.assertEqual(raw, b'abcdefghij')
                with self.assertRaisesRegex(CaptureError, 'revision changed'):
                    with captured_bytes(root, 'file', 10): (p/'file').write_bytes(b'1234567890')

if __name__=='__main__': unittest.main()
