"""Tests of the site checks (Design 134, decision 10) on small exported folders."""
import json
from pathlib import Path
import tempfile
import unittest

import site_check as check

CAPTION = '<div class="example-caption"><span>Compiled and run on release 1</span></div>'


def figure(code='x'):
    return f'<figure class="example">{CAPTION}<pre><code class="language-rava">{code}</code></pre></figure>'


class Folder(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.out = Path(self.scratch.name)

    def tearDown(self):
        self.scratch.cleanup()

    def page(self, url, body, label=True):
        path = self.out / url.strip('/') / 'index.html' if url.strip('/') else self.out / 'index.html'
        path.parent.mkdir(parents=True, exist_ok=True)
        text = f'<html><body>{"<div>Release candidate 1</div>" if label else ""}<main>{body}</main><script>var hidden = "not text";</script></body></html>'
        path.write_text(text)

    def json(self, name, value):
        (self.out / name).write_text(json.dumps(value))


class Examples(Folder):
    def test_rava_blocks_must_sit_in_a_captioned_example(self):
        self.page('/a/', figure())
        self.assertEqual(check.check_examples(self.out), [])
        self.page('/b/', '<pre><code class="language-rava">loose</code></pre>')
        problems = check.check_examples(self.out)
        self.assertEqual(len(problems), 1)
        self.assertIn('b/index.html: 1 Rava block(s) outside a captioned example', problems[0])

    def test_an_example_needs_its_caption(self):
        self.page('/a/', '<figure class="example"><pre><code class="language-rava">x</code></pre></figure>')
        self.assertIn('an example without a caption', check.check_examples(self.out)[0])

    def test_other_languages_need_no_example(self):
        self.page('/a/', '<pre><code class="language-sh">ls</code></pre>')
        self.assertEqual(check.check_examples(self.out), [])


class Text(Folder):
    def test_page_text_must_be_in_the_html_and_scripts_do_not_count(self):
        self.page('/docs/', '<h1>Docs</h1><p>Guides show working programs and commands.</p>')
        self.page('/lib/', '<h3 id="reverse">reverse</h3>')
        self.json('search-index.json', {'entries': [
            {'url': '/docs/', 'title': 'Docs', 'section': 'Docs', 'headings': [], 'text': 'Guides show working programs and commands.'},
            {'url': '/lib/#reverse', 'title': 'Rava.List: reverse', 'section': 'Library', 'headings': [], 'text': 'x'},
        ]})
        self.assertEqual(check.check_text_without_javascript(self.out), [])
        self.json('search-index.json', {'entries': [
            {'url': '/docs/', 'title': 'Docs', 'section': 'Docs', 'headings': [], 'text': 'not text'},
            {'url': '/lib/#missing', 'title': 't', 'section': 'Library', 'headings': [], 'text': 'x'},
            {'url': '/gone/', 'title': 't', 'section': 'Site', 'headings': [], 'text': 'x'},
        ]})
        problems = check.check_text_without_javascript(self.out)
        self.assertEqual(len(problems), 3)
        self.assertTrue(any('page text is not in the HTML' in p for p in problems))
        self.assertTrue(any('heading is not in the HTML' in p for p in problems))
        self.assertTrue(any('no page' in p for p in problems))


    def test_words_must_all_occur_in_order_with_other_words_between(self):
        self.assertTrue(check.in_order('a b c'.split(), 'a x b y y c z'.split()))
        self.assertFalse(check.in_order('a b c'.split(), 'a c b'.split()))
        self.assertFalse(check.in_order(['missing'], ['a']))
        self.assertTrue(check.in_order([], ['a']))


class Versions(Folder):
    def versions(self, candidate=True):
        self.json('versions.json', {'releases': [{'version': '1', 'candidate': candidate, 'language': '0.0.2'}], 'languages': ['0.0.2'], 'latest': {'release': '1', 'language': '0.0.2'}})

    def test_a_build_needs_its_release_and_language_pages(self):
        self.versions()
        self.assertEqual(len(check.check_versions(self.out)), 3)
        for url in ('/docs/1/', '/docs/1/library/', '/spec/0.0.2/'):
            self.page(url, 'x')
        self.assertEqual(check.check_versions(self.out), [])
        self.assertIn('does not list the release 2', check.check_versions(self.out, '2')[0])

    def test_every_page_of_a_release_candidate_carries_its_label(self):
        self.versions()
        for url in ('/docs/1/', '/docs/1/library/', '/spec/0.0.2/'):
            self.page(url, 'x')
        self.page('/learn/', 'x', label=False)
        problems = check.check_versions(self.out)
        self.assertEqual(len(problems), 1)
        self.assertIn('learn/index.html: a release candidate page without its label', problems[0])
        self.versions(candidate=False)
        self.assertEqual(check.check_versions(self.out), [])


class Helpers(unittest.TestCase):
    def test_visible_text_drops_scripts_styles_and_tags(self):
        self.assertEqual(check.visible_text('<style>a{}</style><p>One &amp; <b>two</b></p><script>x()</script>'), 'One & two')

    def test_a_program_named_by_a_relative_path_runs_from_any_folder(self):
        self.assertEqual(check.program('target/release/rava'), str(Path('target/release/rava').resolve()))
        self.assertTrue(Path(check.program('target/release/rava')).is_absolute())
        self.assertEqual(check.program('/opt/rava/bin/rava'), '/opt/rava/bin/rava')
        self.assertEqual(check.program('rava'), 'rava')

    def test_urls_map_to_exported_pages(self):
        out = Path('/o')
        self.assertEqual(check.page_for(out, '/'), out / 'index.html')
        self.assertEqual(check.page_for(out, '/docs/1/#a'), out / 'docs/1/index.html')


if __name__ == '__main__':
    unittest.main()
