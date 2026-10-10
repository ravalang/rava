"""The editor gate must reject missing coverage and actual grammar/query defects."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import verify_zed

ROOT = Path(__file__).resolve().parent.parent
TOOL = Path(os.environ.get('RAVA_TREE_SITTER', ROOT / 'target/verification-tools/tree-sitter'))


class EditorGateTests(unittest.TestCase):
    def test_empty_corpus_and_missing_query_family_fail(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with self.assertRaisesRegex(ValueError, '96 maintained'):
                verify_zed.inventory(root)
            for parent in ['examples', 'docs/spec/v0.1/examples', 'editors/zed-rava/languages/rava', 'editors/tree-sitter-rava/test/corpus']:
                shutil.copytree(ROOT / parent, root / parent)
            verify_zed.inventory(root)
            (root / 'editors/zed-rava/languages/rava/outline.scm').unlink()
            with self.assertRaisesRegex(ValueError, 'eight required'):
                verify_zed.inventory(root)

    def test_verifier_invocations_keep_distinct_private_caches_and_caller_environment(self):
        # Stop at the child-process boundary; this regression runs without a CLI
        # build while still exercising main's actual environment handoff.
        class ChildReached(Exception):
            pass

        caches = []
        caller = {'PATH': '/caller/path', 'TREE_SITTER_LIBDIR': '/caller/cache',
                  'RAVA_CACHE_TEST': 'preserved'}
        pin = json.loads((ROOT / 'tools/verification_tools.json').read_text())['tree_sitter']['version']
        with tempfile.TemporaryDirectory() as directory:
            tool = Path(directory) / 'tree-sitter'
            tool.touch()

            def child(arguments, **options):
                self.assertEqual(arguments[1], 'test')
                environment = options['env']
                self.assertEqual(environment['PATH'], caller['PATH'])
                self.assertEqual(environment['RAVA_CACHE_TEST'], caller['RAVA_CACHE_TEST'])
                self.assertEqual(set(environment), set(caller))
                cache = Path(environment['TREE_SITTER_LIBDIR'])
                self.assertNotEqual(str(cache), caller['TREE_SITTER_LIBDIR'])
                self.assertEqual(cache.parent, Path(arguments[-1]).parent)
                self.assertTrue(cache.is_dir())
                self.assertFalse((cache / 'rava.dylib').exists())
                (cache / 'rava.dylib').write_bytes(b'one invocation')
                caches.append(cache)
                raise ChildReached

            with patch.dict(os.environ, caller, clear=True), \
                 patch.object(verify_zed.subprocess, 'check_output', return_value=f'tree-sitter {pin}'), \
                 patch.object(verify_zed.subprocess, 'run', side_effect=child):
                for index in range(2):
                    with self.assertRaises(ChildReached):
                        verify_zed.main(['--tree-sitter', str(tool), '--report',
                                         str(Path(directory) / f'report-{index}.json')])
                    self.assertEqual(dict(os.environ), caller)
                    self.assertFalse(caches[-1].exists())
        self.assertEqual(len(caches), 2)
        self.assertNotEqual(caches[0], caches[1])

    def test_real_query_and_parser_compilation_reject_corruption(self):
        self.assertTrue(TOOL.is_file(), 'install the pinned verifier with tools/install_tree_sitter.py')
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            grammar = root / 'editors/tree-sitter-rava'
            shutil.copytree(ROOT / 'editors/tree-sitter-rava', grammar)
            source = root / 'main.rava'
            source.write_text('def main() ret Int =\n  return 42\n')
            config = root / 'config.json'
            config.write_text(json.dumps({'parser-directories': [str(root / 'editors')]}))
            environment = verify_zed.tree_sitter_environment(root)
            query = root / 'invalid.scm'
            query.write_text('(rava_review_nonexistent_node) @variable\n')
            result = subprocess.run([TOOL, 'query', query, source, '--config-path', config], cwd=grammar, capture_output=True, text=True, timeout=60, env=environment)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('Invalid node type', result.stderr)
            parser = grammar / 'src/parser.c'
            parser.write_text('#error deliberate editor gate corruption\n' + parser.read_text())
            result = subprocess.run([TOOL, 'parse', '--rebuild', source, '--config-path', config], cwd=grammar, capture_output=True, text=True, timeout=60, env=environment)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('deliberate editor gate corruption', result.stderr)


if __name__ == '__main__': unittest.main()
