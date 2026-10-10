import contextlib,io,json,tempfile,unittest
from pathlib import Path
from unittest.mock import patch
from driver import Case,main,html_tree,markdown_tree,string,function,output_problem
from native_qualification import ProcessResult
class OracleTests(unittest.TestCase):
    def test_escaped_markup_is_text(self):
        self.assertNotEqual(html_tree('<p>&lt;script&gt;x&lt;/script&gt;</p>'),html_tree('<p><script>x</script></p>'))
    def test_values_and_whitespace_remain_exact(self):
        self.assertNotEqual(html_tree('<p> x </p>'),html_tree('<p>x</p>'))
        self.assertNotEqual(html_tree('<a href="https://good.test">x</a>'),html_tree('<a href="https://bad.test">x</a>'))
    def test_entities_attribute_order_and_void(self):
        self.assertEqual(html_tree('<p title="&amp;" id="x">a&#xE9;<br /></p>'),html_tree('<p id="x" title="&">aé<br></p>'))
    def test_root_text_whitespace_remains_data(self):
        self.assertNotEqual(html_tree(' '),html_tree(''))
        self.assertNotEqual(html_tree('<p>x</p> '),html_tree('<p>x</p>'))
    def test_malformed_output_fails(self):
        with self.assertRaises(ValueError):html_tree('<p>x</div>')
        with self.assertRaises(ValueError):html_tree('<p>x')
    def test_source_escaping(self):self.assertEqual(string('é\x00\n"'),r'"é\u{0}\n\""')
class SourceFixtureTests(unittest.TestCase):
    def test_document_literal_bytes_survive_function_indentation(self):
        source=function('let doc be markdown"""```\n  code\n```"""\nreturn "ok"')
        self.assertIn('markdown"""```\n  code\n```"""',source)
        self.assertTrue(source.endswith('  return "ok"\n'))
    def test_root_text_removes_only_terminal_print_newline(self):
        self.assertEqual(output_problem('text\n',Case('x','source','text',mode='html')),'')
        self.assertEqual(output_problem('text\n\n',Case('x','source','text\n',mode='html')),'')
        self.assertNotEqual(output_problem('text',Case('x','source','text',mode='html')),'')
class MarkdownOracleTests(unittest.TestCase):
    def test_block_container_whitespace_is_normalized(self):
        self.assertEqual(markdown_tree('<blockquote>\n<p>x</p>\n</blockquote>'),markdown_tree('<blockquote><p>x</p></blockquote>'))
    def test_tight_list_inline_spacing_remains_content(self):
        self.assertNotEqual(markdown_tree('<ul><li><em>a</em> <em>b</em></li></ul>'),markdown_tree('<ul><li><em>a</em><em>b</em></li></ul>'))
    def test_inline_text_and_code_whitespace_are_preserved(self):
        self.assertNotEqual(markdown_tree('<p>x\ny</p>'),markdown_tree('<p>x y</p>'))
        self.assertNotEqual(markdown_tree('<pre><code>x\n</code></pre>'),markdown_tree('<pre><code>x</code></pre>'))
class RunnerTests(unittest.TestCase):
    def exercise(self,reject=False,wrongcode=False,wrongoutput=False,native=False):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);c=root/'compiler';r=root/'runtime';c.write_bytes(b'compiler');r.write_bytes(b'runtime');report=root/'report.json'
            case=Case('case','source',diagnostic='E_TYPE') if reject else Case('case','source','ok')
            def run(args,**kw):
                args=list(map(str,args));code=0;out=err=''
                if 'check' in args:
                    code=1 if reject else 0;data=json.dumps({'success':not reject,'diagnostics':[{'code':'E_TYPE'}] if reject else []})
                    if reject:err=data
                    else:out=data
                    if wrongcode:code=1-code
                elif 'reference' in args:out=json.dumps({'success':True,'output':'wrong\n' if wrongoutput else 'ok\n'})
                elif 'build' in args:Path(args[args.index('-o')+1]).write_bytes(b'\x7fELFvalue')
                else:out='wrong\n' if wrongoutput else 'ok\n'
                return ProcessResult(args,code,out,err,.001)
            arguments=['--compiler',str(c),'--runtime',str(r),'--report',str(report)]+(['--native'] if native else [])
            with patch('driver.run_command',side_effect=run),contextlib.redirect_stdout(io.StringIO()):result=main([case],arguments)
            return result,json.loads(report.read_text())
    def test_positive(self):self.assertEqual(self.exercise()[0],0)
    def test_negative_stderr(self):self.assertEqual(self.exercise(reject=True)[0],0)
    def test_wrong_exit_on_success(self):self.assertEqual(self.exercise(wrongcode=True)[0],1)
    def test_wrong_exit_on_failure(self):self.assertEqual(self.exercise(reject=True,wrongcode=True)[0],1)
    def test_wrong_output(self):self.assertEqual(self.exercise(wrongoutput=True)[0],1)
    def test_native_path(self):
        code,result=self.exercise(native=True);self.assertEqual(code,0);self.assertEqual(len(result['results'][0]['processes']),4)
if __name__=='__main__':unittest.main()
