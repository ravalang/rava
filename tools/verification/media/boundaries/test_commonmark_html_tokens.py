import unittest
from commonmark_html_tokens import tokens
class PrimaryHtmlTokens(unittest.TestCase):
    def test_text_quote_equivalence(self):self.assertEqual(tokens('<p>" &amp; x</p>\n'),tokens('<p>&quot; &amp; x</p>\n'))
    def test_raw_unclosed_html_is_retained(self):self.assertEqual(tokens('<table><tr><td>text'),[('start','table',()),('start','tr',()),('start','td',()),('text','text')])
    def test_inline_space_preserved(self):self.assertNotEqual(tokens('<p><em>a</em> <em>b</em></p>'),tokens('<p><em>a</em><em>b</em></p>'))
    def test_comments_and_raw_script_remain_visible(self):
        self.assertNotEqual(tokens('<p>x</p><!-- note -->'),tokens('<p>x</p>'))
        self.assertNotEqual(tokens('<script>&amp;</script>'),tokens('<script>&</script>'))
    def test_void_end_spelling(self):self.assertEqual(tokens('<p>x<br />y</p>'),tokens('<p>x<br>y</p>'))
if __name__=='__main__':unittest.main()
