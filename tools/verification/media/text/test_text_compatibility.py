import contextlib,io,json,tempfile,unittest
from pathlib import Path
from unittest.mock import patch
from text_compatibility import main,rava_string
from native_qualification import ProcessResult
class HarnessTests(unittest.TestCase):
    def exercise(self,reject=False,wrong_code=False,wrong_output=False,native=False):
        with tempfile.TemporaryDirectory() as name:
            root=Path(name);c=root/'compiler';r=root/'runtime';c.write_bytes(b'compiler');r.write_bytes(b'runtime')
            row={'name':'test','source':'source',**({'diagnostic':'E_TYPE'} if reject else {'expected':'ok\n'})}
            (root/'fixtures.json').write_text(json.dumps([row]));report=root/'report.json'
            def run(args,**kwargs):
                args=list(map(str,args));stdout=stderr='';code=0
                if 'check' in args:
                    code=1 if reject else 0
                    data=json.dumps({'success':not reject,'diagnostics':[{'code':'E_TYPE'}] if reject else []})
                    if reject:stderr=data
                    else:stdout=data
                    if wrong_code:code=0 if reject else 1
                elif 'build' in args:Path(args[args.index('-o')+1]).write_bytes(b'\x7fELFtest')
                else:stdout='wrong\n' if wrong_output else 'ok\n'
                return ProcessResult(args,code,stdout,stderr,.001)
            args=['--compiler',str(c),'--runtime',str(r),'--fixtures',str(root/'fixtures.json'),'--report',str(report)]+(['--native'] if native else [])
            with patch('text_compatibility.run_command',side_effect=run),contextlib.redirect_stdout(io.StringIO()):code=main(args)
            return code,json.loads(report.read_text())
    def test_error_json_uses_stderr(self):self.assertEqual(self.exercise(reject=True)[0],0)
    def test_success_json_uses_stdout(self):self.assertEqual(self.exercise()[0],0)
    def test_failure_exit_cannot_be_overridden_by_success(self):self.assertEqual(self.exercise(wrong_code=True)[0],1)
    def test_success_exit_cannot_hide_rejection(self):self.assertEqual(self.exercise(reject=True,wrong_code=True)[0],1)
    def test_output_mismatch_fails(self):self.assertEqual(self.exercise(wrong_output=True)[0],1)
    def test_native_uses_four_steps(self):
        code,r=self.exercise(native=True);self.assertEqual(code,0);self.assertEqual(len(r['results'][0]['processes']),4)
    def test_scalar_escapes(self):self.assertEqual(rava_string('\x00é\n'),r'"\u{0}é\n"')
if __name__=='__main__':unittest.main()
