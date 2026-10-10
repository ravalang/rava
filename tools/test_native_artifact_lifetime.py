"""Generated programs have case-local lifetime and source evidence is retained."""
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from native_qualification import Qualification, ProcessResult, program, source_case

class ArtifactLifetimeTests(unittest.TestCase):
    def qualifier(self, base):
        compiler=base/'compiler';runtime=base/'runtime';compiler.write_bytes(b'compiler');runtime.write_bytes(b'runtime')
        q=Qualification(compiler,runtime,base/'report.json',profile='scalar',timeout=2,seed=1,generated=0,malformed=0)
        q.root=base/'scratch';q.root.mkdir();return q

    def test_release_keeps_source_and_rejects_external_paths(self):
        with tempfile.TemporaryDirectory() as tmp:
            base=Path(tmp);q=self.qualifier(base);source,exe=q.new_source(b'source');exe.write_bytes(b'binary')
            q.release_executable(exe);self.assertFalse(exe.exists());self.assertEqual(source.read_bytes(),b'source')
            with self.assertRaises(ValueError):q.release_executable(q.compiler)
            self.assertEqual(q.compiler.read_bytes(),b'compiler')

    def test_symbolic_and_directory_paths_are_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            q=self.qualifier(Path(tmp));link=q.root/'linked';link.symlink_to(q.compiler)
            with self.assertRaises(ValueError):q.release_executable(link)
            with self.assertRaises(ValueError):q.release_executable(q.root)
            self.assertTrue(link.is_symlink());q.release_executable(None)

    def test_successful_cases_release_binaries_and_preserve_sources(self):
        with tempfile.TemporaryDirectory() as tmp:
            q=self.qualifier(Path(tmp))
            def invoke(args,**kwargs):
                if args[0]=='build':Path(args[args.index('-o')+1]).write_bytes(b'\x7fELF'+b'x'*65536)
                return ProcessResult([str(x) for x in args],0,'','',0.001)
            q.invoke=invoke
            with patch('native_qualification.run_command',return_value=ProcessResult(['app'],0,'42\n','',0.001)):
                for i in range(40):q.source_test(source_case('ok_'+str(i),program('42'),output='42\n'))
            self.assertTrue(all(r['status']=='passed' for r in q.results))
            self.assertEqual(len(list(q.root.rglob('input.rava'))),40)
            self.assertEqual(list(q.root.rglob('app')),[])

    def test_unexpected_results_retain_the_generated_binary(self):
        with tempfile.TemporaryDirectory() as tmp:
            q=self.qualifier(Path(tmp))
            def invoke(args,**kwargs):
                if args[0]=='build':Path(args[args.index('-o')+1]).write_bytes(b'\x7fELFtest')
                return ProcessResult([str(x) for x in args],0,'','',0.001)
            q.invoke=invoke
            with patch('native_qualification.run_command',return_value=ProcessResult(['app'],0,'wrong\n','',0.001)):
                q.source_test(source_case('failure',program('42'),output='42\n'))
            self.assertEqual(q.results[0]['status'],'failed')
            self.assertEqual(len(list(q.root.rglob('app'))),1)
if __name__=='__main__':unittest.main()
