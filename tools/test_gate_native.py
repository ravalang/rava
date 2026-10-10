import json
import os
from pathlib import Path
import sys
import tempfile
import unittest

import gate_native


class NativeSteps(unittest.TestCase):
    def test_a_finished_step_is_reused_in_place(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            output = root / 'attempt-01'
            command = [sys.executable, '-c', f'import pathlib; p = pathlib.Path({str(output)!r}); '
                       'p.mkdir(exist_ok=True); (p / "execution.json").write_text("{\\"status\\": \\"ok\\"}"); '
                       f'pathlib.Path({str(root / "count")!r}).open("a").write("x")']
            accept = lambda receipt: json.loads(receipt.read_text())['status'] == 'ok'
            first = gate_native.run_or_reuse(root / 'store', 'native', {'source': 'a'}, output, 'execution.json',
                                             command, 'c', accept)
            second = gate_native.run_or_reuse(root / 'store', 'native', {'source': 'a'}, root / 'attempt-02',
                                              'execution.json', command, 'c', accept)
            self.assertEqual((first[0], second[0]), ('ran', 'reused'))
            self.assertEqual(second[1], output)
            self.assertEqual((root / 'count').read_text(), 'x')
            changed = gate_native.run_or_reuse(root / 'store', 'native', {'source': 'b'}, output, 'execution.json',
                                               command, 'c', accept)
            self.assertEqual(changed[0], 'ran')

    def test_a_changed_receipt_or_failed_run_is_not_reused(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            output = root / 'attempt'
            output.mkdir()
            receipt = output / 'execution.json'
            receipt.write_text('{"status": "ok"}')
            gate_native.save(root / 'store', 'native', 'k' * 64, output, receipt, 'c')
            self.assertIsNotNone(gate_native.lookup(root / 'store', 'native', 'k' * 64))
            receipt.write_text('{"status": "changed"}')
            self.assertIsNone(gate_native.lookup(root / 'store', 'native', 'k' * 64))
            failed = gate_native.run_or_reuse(root / 'store', 'native', {'x': 1}, output, 'execution.json',
                                              [sys.executable, '-c', 'raise SystemExit(1)'], 'c', lambda _: True)
            self.assertEqual(failed[0], 'failed')
            self.assertIsNone(gate_native.lookup(root / 'store', 'native', gate_native.step_key('native', {'x': 1})))

    def test_a_fresh_run_gets_the_environment_its_key_describes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            output = root / 'attempt'
            command = [sys.executable, '-c', f'import json, os, pathlib; p = pathlib.Path({str(output)!r}); '
                       'p.mkdir(); (p / "execution.json").write_text(json.dumps({"sdk": os.environ.get("SDKROOT")}))']
            env = dict(os.environ, SDKROOT='/selected/sdk')
            ran = gate_native.run_or_reuse(root / 'store', 'native', {'environment': {'SDKROOT': '/selected/sdk'}},
                                           output, 'execution.json', command, 'c', lambda _: True, env=env)
            self.assertEqual(ran[0], 'ran')
            self.assertEqual(json.loads((output / 'execution.json').read_text()), {'sdk': '/selected/sdk'})

    def test_os_cache_header_changes_the_identity(self):
        with tempfile.TemporaryDirectory() as directory:
            cache = Path(directory) / 'cache'
            cache.write_bytes(b'uuid-1' + bytes(100))
            first = gate_native.header_digest(cache)
            cache.write_bytes(b'uuid-2' + bytes(100))
            self.assertNotEqual(first, gate_native.header_digest(cache))
            self.assertIsNone(gate_native.header_digest(Path(directory) / 'absent'))


if __name__ == '__main__':
    unittest.main()
