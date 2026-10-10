"""Tests of Design 128's citation and link check for a published tree."""
from pathlib import Path
import subprocess
import tempfile
import unittest

import published_citations as check

# Fixture citations are assembled from parts, so this file cites no design itself.
WORD = 'Des' + 'ign'
NOTES = 'docs/' + 'design'


def tree(root, files):
    for name, text in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    subprocess.run(['git', 'init', '-q'], cwd=root, check=True)
    subprocess.run(['git', 'add', '-A'], cwd=root, check=True)


class PublishedCitations(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.root = Path(self.scratch.name)

    def tearDown(self):
        self.scratch.cleanup()

    def roles(self):
        return [(hit['role'], hit['path']) for hit in check.check(self.root)]

    def test_a_citation_of_a_design_without_its_note_fails(self):
        tree(self.root, {f'{NOTES}/12-kept.md': f'# {WORD} 12\n',
                         'crates/a/src/lib.rs': f'// Follows {WORD} 12 and {WORD}s 12 and 40.\n'})
        self.assertEqual(self.roles(), [('design-citation', 'crates/a/src/lib.rs')])

    def test_citations_and_links_that_resolve_pass(self):
        tree(self.root, {f'{NOTES}/12-kept.md': f'# {WORD} 12\n',
                         'docs/guides/A.md': f'See [{WORD} 12](../{NOTES[5:]}/12-kept.md) and [web](https://example.com).\n'})
        self.assertEqual(self.roles(), [])

    def test_links_that_leave_the_tree_or_name_nothing_fail(self):
        tree(self.root, {f'{NOTES}/12-kept.md': f'# {WORD} 12\n',
                         'docs/guides/A.md': f'[gone](../{NOTES[5:]}/13-gone.md) [out](../../../outside.md)\n'})
        self.assertEqual(self.roles(), [('link', 'docs/guides/A.md'), ('link', 'docs/guides/A.md')])

    def test_absence_fails(self):
        tree(self.root, {})
        self.assertEqual(self.roles(), [('missing', str(self.root))])
        with tempfile.TemporaryDirectory() as other:
            other = Path(other)
            tree(other, {'README.md': f'{WORD} 3 explains it.\n'})
            self.assertEqual([hit['role'] for hit in check.check(other)], ['design-citation'])

    def test_binary_files_are_not_read_as_text(self):
        tree(self.root, {f'{NOTES}/12-kept.md': 'x\n'})
        (self.root / 'blob.bin').write_bytes(b'\0' + WORD.encode() + b' 99\0')
        subprocess.run(['git', 'add', '-A'], cwd=self.root, check=True)
        self.assertEqual(self.roles(), [])


if __name__ == '__main__':
    unittest.main()
