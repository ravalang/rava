"""Execution input, journal and cancellation boundary regressions."""
import copy
import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from configuration_host.bounds import Budget, CaptureError
from configuration_host.execution_io import (Directory, Journal, JournalProbes, JOURNAL_BYTES,
                                              Interrupted, read_json, timed)
from configuration_host.execution_plan import MACOS, LINUX, load, validate, disjoint_output
from configuration_host.probe import Result


def plan(root):
    paths = {name: root/name for name in ('source','target','registry','wasi','sdk','resource','tools','out')}
    for value in paths.values():
        value.mkdir()
    for name in ('docker','tree','manifest'):
        paths[name] = root/name
        paths[name].write_text('input')
    entries = {name:name for name in ('cc','ld','tapi','inspector','lto')}
    for name in entries:
        (paths['tools']/name).write_text('tool')
    return {'schema':'rava.host-qualification-execution','version':1,
        'workspace':str(paths['source']), 'source_manifest':str(paths['manifest']),
        'output':str(paths['out']/'attempt'),
        'macos':{'target_directory':str(paths['target']),
            'build_environment':{name:str(root) for name in ('PATH','HOME','CARGO_HOME','RUSTUP_HOME','TMPDIR')},
            'native':{'tool':str(paths['tools']),'sysroot':str(paths['sdk']),
                      'resource':str(paths['resource']),'entries':entries}},
        'linux':{'docker':str(paths['docker']),'image':'sha256:'+'a'*64,
                 'registry':str(paths['registry']),'tree_sitter':str(paths['tree']),
                 'wasi_stdlib':str(paths['wasi']), 'native':{'tool':'/','sysroot':'/',
                 'resource':'/resource','entries':{name:name for name in ('cc','ld','inspector','loader')}}}}


class PlanTests(unittest.TestCase):
    def test_closed_bounds_are_checked_before_filesystem(self):
        with tempfile.TemporaryDirectory() as temp:
            value=plan(Path(temp)); validate(value)
            for change in (lambda v:v.update(extra=True), lambda v:v.update(version=True),
                           lambda v:v.update(workspace='/'+'x'*4097),
                           lambda v:v['linux'].update(image='latest'),
                           lambda v:v['macos']['build_environment'].pop('HOME'),
                           lambda v:v['linux']['native'].update(tool='/alternate')):
                broken=copy.deepcopy(value); change(broken)
                with patch('builtins.open',side_effect=AssertionError('unexpected I/O')):
                    with self.assertRaises(CaptureError): validate(broken)

    def test_complete_original_manifest_is_retained(self):
        with tempfile.TemporaryDirectory() as temp:
            value=plan(Path(temp)); source=Path(value['workspace'])/'one'
            source.write_bytes(b'original')
            raw=json.dumps({'commit':'a'*40,'timestamp':1,
                            'files':{'one':hashlib.sha256(b'original').hexdigest()}}).encode()
            Path(value['source_manifest']).write_bytes(raw)
            selected=Path(temp)/'plan.json'; selected.write_text(json.dumps(value))
            loaded=load(selected,Budget())
            self.assertEqual(loaded.source_raw,raw)
            self.assertEqual(loaded.output,Path(value['output']).resolve())
            source.write_bytes(b'changed')
            with self.assertRaises(ValueError): loaded.check()

    def test_output_alias_overlap_is_rejected(self):
        with tempfile.TemporaryDirectory() as temp:
            value=plan(Path(temp)); root=Path(temp)
            (root/'alias').symlink_to(value['workspace'],target_is_directory=True)
            value['output']=str(root/'alias'/'result')
            with self.assertRaisesRegex(CaptureError,'overlap'): disjoint_output(value)
            value['output']=str(root/'target'/'result')
            with self.assertRaisesRegex(CaptureError,'overlap'): disjoint_output(value)

    def test_duplicate_and_oversized_json_reject(self):
        with tempfile.TemporaryDirectory() as temp:
            target=Path(temp)/'input'
            target.write_bytes(b'{"x":1,"x":2}')
            with self.assertRaises(CaptureError): read_json(target,1024,Budget())
            target.write_bytes(b'x'*1025)
            budget=Budget()
            with self.assertRaises(CaptureError): read_json(target,1024,budget)
            self.assertEqual(budget.retained,0)


class JournalTests(unittest.TestCase):
    def test_failed_probe_raw_bytes_precede_require_success(self):
        with tempfile.TemporaryDirectory() as temp:
            budget=Budget()
            with Directory(Path(temp)/'output',budget) as directory:
                journal=Journal(directory)
                try:
                    probes=JournalProbes(budget,directory)
                    result=probes.run([sys.executable,'-c',"import sys;print('out');sys.stderr.write('bad');sys.exit(7)"],{})
                    with self.assertRaises(CaptureError): result.require_success()
                    self.assertEqual((directory.path/'probe-00000.stdout').read_bytes(),b'out\n')
                    self.assertEqual((directory.path/'probe-00000.stderr').read_bytes(),b'bad')
                    self.assertEqual(json.loads((directory.path/'probe-00000.json').read_bytes())['exit_code'],7)
                finally: journal.close()

    def test_failure_journal_survives_exhausted_capture_allowance(self):
        with tempfile.TemporaryDirectory() as temp:
            budget=Budget()
            with Directory(Path(temp)/'output',budget) as directory:
                journal=Journal(directory)
                try:
                    journal.progress('roots-pinned',MACOS,'development')
                    budget.reserve(budget.limits.metadata-budget.retained)
                    with self.assertRaises(CaptureError) as caught: budget.reserve(1)
                    journal.failed(caught.exception,MACOS,'development')
                    record=json.loads((directory.path/'failure.json').read_bytes())
                    self.assertEqual(record['budget']['retained'],budget.limits.metadata)
                    self.assertEqual(record['phase'],'roots-pinned')
                finally: journal.close()

    def test_progress_is_append_only_and_destination_is_create_only(self):
        with tempfile.TemporaryDirectory() as temp:
            budget=Budget(); output=Path(temp)/'output'
            with Directory(output,budget) as directory:
                journal=Journal(directory)
                try:
                    journal.progress('one',MACOS)
                    original=(output/'progress.jsonl').read_bytes()
                    journal.progress('two',LINUX)
                    self.assertTrue((output/'progress.jsonl').read_bytes().startswith(original))
                    directory.json('final.json',{'status':'failed','exit':-9})
                    with self.assertRaises(FileExistsError): directory.json('final.json',{})
                finally: journal.close()
            with self.assertRaises(FileExistsError): Directory(output,Budget())

    def test_reserved_json_streams_large_borrowed_arguments(self):
        with tempfile.TemporaryDirectory() as temp:
            budget=Budget()
            with Directory(Path(temp)/'output',budget) as directory:
                journal=Journal(directory)
                try:
                    args=tuple('a'*4096 for _ in range(80))
                    budget.reserve(1024*1024)
                    original=Result(args,(), '/',0,None,1,b'',b'')
                    probes=JournalProbes(budget,directory)
                    with patch('configuration_host.execution_io.Probes.run',return_value=original): probes.run()
                    self.assertEqual(json.loads((directory.path/'probe-00000.json').read_bytes())['arguments'],list(args))
                finally: journal.close()

    def test_reserved_dictionary_workspace_and_filename_preflight(self):
        with tempfile.TemporaryDirectory() as temp:
            budget=Budget()
            with Directory(Path(temp)/'output',budget) as directory:
                journal=Journal(directory)
                try:
                    wide={str(index):0 for index in range(3000)}
                    with self.assertRaisesRegex(CaptureError,'workspace'):
                        directory.json('wide.json',wide,reserved=True)
                    self.assertFalse((directory.path/'wide.json').exists())
                    with self.assertRaises(CaptureError): directory.json('../escape',{},reserved=True)
                    self.assertFalse((directory.path.parent/'escape').exists())
                finally: journal.close()

    def test_signal_unwinds_probe_group_and_restores_handlers(self):
        with tempfile.TemporaryDirectory() as temp:
            # Separate process avoids altering the test runner's signal policy.
            script='''import os,signal,sys
from pathlib import Path
from configuration_host.bounds import Budget
from configuration_host.execution_io import Directory,Journal,JournalProbes,Interrupted,timed
b=Budget()
with Directory(Path(sys.argv[1]),b) as d:
 j=Journal(d)
 try:
  try:
   with timed(.15):
    JournalProbes(b,d).run([sys.executable,'-c',"import os,time; print(os.getpid(),flush=True); time.sleep(30)"],{})
  except Interrupted as e: j.failed(e,'test')
  else: raise AssertionError('deadline did not interrupt')
 finally: j.close()
assert signal.getitimer(signal.ITIMER_REAL)==(0.0,0.0)
'''
            result=subprocess.run([sys.executable,'-c',script,str(Path(temp)/'output')],
                env={**os.environ,'PYTHONPATH':str(Path(__file__).parent)},capture_output=True,timeout=5)
            self.assertEqual(result.returncode,0,result.stderr)
            failure=json.loads((Path(temp)/'output/failure.json').read_bytes())
            self.assertEqual(failure['error']['class'],'Interrupted')
            self.assertEqual(list((Path(temp)/'output').glob('probe-*')),[])


if __name__=='__main__': unittest.main()
