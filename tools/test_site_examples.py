"""Tests of the site's example checker (Design 134, decision 2), with a stub toolchain."""
import json
from pathlib import Path
import stat
import tempfile
import textwrap
import unittest

import site_examples as examples

STUB = textwrap.dedent('''\
    #!/usr/bin/env python3
    import sys
    from pathlib import Path
    args = sys.argv[1:]
    if args == ['--version']:
        print('rava 9.9.9 (stub)')
        raise SystemExit(0)
    command, target = args[0], Path(args[-1])
    text = target.read_text()
    if target.name == 'rava.toml':
        text += ''.join(path.read_text() for path in sorted(target.parent.glob('*.rava')))
    if command == 'check':
        if 'BROKEN' in text:
            print('E_PARSE this does not compile', file=sys.stderr)
            raise SystemExit(1)
        raise SystemExit(0)
    if 'FAULT' in text:
        print('fault at run time', file=sys.stderr)
        raise SystemExit(2)
    print('42')
''')


class Checker(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.root = Path(self.scratch.name) / 'repo'
        self.root.mkdir()
        self.rava = Path(self.scratch.name) / 'rava'
        self.rava.write_text(STUB)
        self.rava.chmod(self.rava.stat().st_mode | stat.S_IEXEC)

    def tearDown(self):
        self.scratch.cleanup()

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def run_checker(self):
        output = self.root / 'out.json'
        code = examples.main(['--root', str(self.root), '--rava', str(self.rava), '--output', str(output)])
        return code, output

    def test_guide_blocks_are_extracted_in_order_with_their_labels(self):
        self.write('docs/guides/A.md', 'Text\n\n```rava\ndef main() ret Int =\n  return 1\n```\n\n'
                   '```sh\nrava run\n```\n\n```rava illustrative\nfragment\n```\n')
        found, errors = examples.collect(self.root)
        self.assertEqual(errors, [])
        self.assertEqual(list(found), ['docs/guides/A.md#0', 'docs/guides/A.md#1'])
        self.assertFalse(found['docs/guides/A.md#0']['illustrative'])
        self.assertTrue(found['docs/guides/A.md#1']['illustrative'])

    def test_results_record_the_release_the_status_and_the_output(self):
        self.write('docs/guides/A.md', '```rava\ndef main() ret Int =\n  return 1\n```\n\n'
                   '```rava\ndef helper(x of Int) ret Int =\n  return x\n```\n\n```rava illustrative\nfragment\n```\n')
        code, output = self.run_checker()
        self.assertEqual(code, 0)
        record = json.loads(output.read_text())
        self.assertEqual(record['release'], '9.9.9')
        by_status = {key: value['status'] for key, value in record['examples'].items()}
        self.assertEqual(by_status, {'docs/guides/A.md#0': 'run', 'docs/guides/A.md#1': 'checked',
                                     'docs/guides/A.md#2': 'illustrative'})
        self.assertEqual(record['examples']['docs/guides/A.md#0']['stdout'], '42\n')

    def test_a_block_that_does_not_compile_fails_unless_it_is_illustrative(self):
        self.write('docs/guides/A.md', '```rava\nBROKEN\n```\n')
        code, output = self.run_checker()
        self.assertEqual(code, 1)
        self.assertFalse(output.exists())
        self.write('docs/guides/A.md', '```rava illustrative\nBROKEN\n```\n')
        self.assertEqual(self.run_checker()[0], 0)

    def test_a_run_that_fails_is_an_error(self):
        self.write('docs/guides/A.md', '```rava\ndef main() ret Int =\n  FAULT\n```\n')
        self.assertEqual(self.run_checker()[0], 1)

    def test_included_files_are_executed_and_must_exist_inside_the_repository(self):
        self.write('examples/learn/hello.rava', 'def main() ret Int =\n  return 42\n')
        self.write('site/content/a.md', '# A\n\n<!-- example: examples/learn/hello.rava -->\n')
        code, output = self.run_checker()
        self.assertEqual(code, 0)
        record = json.loads(output.read_text())
        self.assertEqual(record['examples']['file:examples/learn/hello.rava']['status'], 'run')
        for text, message in [('<!-- example: examples/missing.rava -->', 'does not exist'),
                              ('<!-- example: ../outside.rava -->', 'outside the repository'),
                              ('<!-- example: examples/learn/notes.txt -->', 'neither')]:
            self.write('examples/learn/notes.txt', 'x')
            self.write('site/content/a.md', text + '\n')
            _, errors = examples.collect(self.root)
            self.assertTrue(any(message in error for error in errors), (text, errors))

    def test_site_pages_hold_no_inline_rava(self):
        self.write('site/content/a.md', '# A\n\n```rava\ndef main() ret Int =\n  return 1\n```\n')
        _, errors = examples.collect(self.root)
        self.assertEqual(len(errors), 1)
        self.assertIn('fenced Rava block', errors[0])
        self.write('site/content/a.md', '# A\n\n```toml\nname = "x"\n```\n')
        self.assertEqual(examples.collect(self.root)[1], [])

    def test_a_project_is_checked_through_its_manifest(self):
        self.write('examples/learn/project/rava.toml', '[project]\nname = "p"\n[modules]\nApp = "app.rava"\n')
        self.write('examples/learn/project/app.rava', 'domain App\ndef main() ret Int =\n  return 42\n')
        self.write('site/content/a.md', '<!-- example: examples/learn/project/rava.toml -->\n')
        code, output = self.run_checker()
        self.assertEqual(code, 0)
        record = json.loads(output.read_text())
        self.assertEqual(record['examples']['file:examples/learn/project/rava.toml']['status'], 'run')
        self.assertEqual(record['examples']['file:examples/learn/project/rava.toml']['package'], ['app.rava'])

    def test_package_entry_with_grant_is_checked_without_running(self):
        self.write('examples/server/rava.toml', '[modules]\nServer = "server.rava"\n')
        self.write('examples/server/server.rava',
                   'domain Server\ndef main(using grant of HttpGrant) ret Unit =\n  FAULT\n')
        self.write('site/content/a.md', '<!-- example: examples/server/rava.toml -->\n')
        code, output = self.run_checker()
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(output.read_text())['examples'][
            'file:examples/server/rava.toml']['status'], 'checked')

    def test_included_package_cannot_read_a_source_outside_the_repository(self):
        self.write('examples/server/rava.toml', '[modules]\nServer = "../../../outside.rava"\n')
        self.write('site/content/a.md', '<!-- example: examples/server/rava.toml -->\n')
        code, output = self.run_checker()
        self.assertEqual(code, 1)
        self.assertFalse(output.exists())

    PACKAGE = ('```toml\n[project]\nname = "p"\n\n[modules]\nModels = "models.rava"\nApplication = "application.rava"\n```\n\n'
               '```rava\n# models.rava\ndomain Models\n```\n\n`application.rava`:\n\n'
               '```rava\ndomain Application\n\ndef main() ret Int =\n  return 42\n```\n\n'
               '```rava illustrative\nnoun team names Models.Team\n```\n')

    def test_a_guide_package_is_checked_and_run_as_one(self):
        self.write('docs/guides/A.md', self.PACKAGE)
        found, errors = examples.collect(self.root)
        self.assertEqual(errors, [])
        self.assertEqual([found[key].get('file') for key in found], ['models.rava', 'application.rava', None])
        code, output = self.run_checker()
        self.assertEqual(code, 0)
        record = json.loads(output.read_text())['examples']
        models, application, fragment = (record[f'docs/guides/A.md#{index}'] for index in range(3))
        self.assertEqual((models['status'], models['source']), ('checked', 'models.rava'))
        self.assertEqual((application['status'], application['stdout']), ('run', '42\n'))
        self.assertEqual(application['package'], ['application.rava', 'models.rava'])
        self.assertEqual(fragment['status'], 'illustrative')

    def test_a_package_member_that_does_not_compile_fails_every_member(self):
        self.write('docs/guides/A.md', self.PACKAGE.replace('domain Models', 'domain Models\nBROKEN'))
        self.assertEqual(self.run_checker()[0], 1)

    def test_a_package_must_show_each_listed_file_once_inside_its_folder(self):
        self.write('docs/guides/A.md', self.PACKAGE.replace('`application.rava`:', 'The application:'))
        self.assertIn('lists application.rava but shows no block', examples.collect(self.root)[1][0])
        self.write('docs/guides/A.md', self.PACKAGE.replace('`application.rava`:', '`models.rava`:'))
        errors = examples.collect(self.root)[1]
        self.assertTrue(any('shows models.rava more than once' in error for error in errors), errors)
        self.write('docs/guides/A.md', self.PACKAGE.replace('"models.rava"', '"../models.rava"'))
        self.assertIn('outside its folder', examples.collect(self.root)[1][0])

    def test_a_manifest_without_modules_does_not_make_a_package(self):
        self.write('docs/guides/A.md', '```toml\n[project]\nname = "p"\n```\n\n```rava\n# models.rava\ndomain Models\n```\n')
        found, errors = examples.collect(self.root)
        self.assertEqual(errors, [])
        self.assertNotIn('package', found['docs/guides/A.md#0'])


if __name__ == '__main__':
    unittest.main()
