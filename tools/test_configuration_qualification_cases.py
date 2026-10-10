"""Actual-file fixtures exercise paired receipt and result refusal paths."""
from contextlib import ExitStack
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import tempfile
import unittest

from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.catalog_assembly import COMMON
from configuration_catalog import _canonical
from configuration_host.inventory import Root
from configuration_host.probe import Probes, Result
from configuration_host.qualification_cases import Inputs, EXPECTED, SEMANTIC_FILES, clean, read_case, receipt
from test_configuration_catalog_assembly import base_inputs

FIXTURES=Path(__file__).parent/'fixtures/configuration-host/qualification'


def hash(data): return hashlib.sha256(data).hexdigest()
def row(name,data,executable=False):
    return {'path':name,'length':len(data),'digest':hash(data),'executable':executable}


class CasesTests(unittest.TestCase):
    def setUp(self):
        self.stack=ExitStack(); self.addCleanup(self.stack.close)
        self.directory=Path(self.stack.enter_context(tempfile.TemporaryDirectory()))
        self.budget=Budget()
        self.roots={}
        for name in ('release','helper','standard','stage'):
            directory=self.directory/name; directory.mkdir()
            self.roots[name]=self.stack.enter_context(Root(directory,self.budget))
        self.fixture=self.stack.enter_context(Root(FIXTURES,self.budget))
        self.base,self.records=base_inputs('aarch64-apple-darwin')
        self.records=deepcopy(self.records)
        for role,name,contents in [('compiler','rava',b'compiler'),('runtime','librava_runtime.a',b'runtime')]:
            target=self.directory/'release/bin'/name; target.parent.mkdir(exist_ok=True)
            target.write_bytes(contents)
            if role=='compiler': target.chmod(0o700)
            for selected in (('compiler','reference') if role=='compiler' else ('runtime',)):
                self.records[self.base['artifacts'][selected]][2]['files']=[row('bin/'+name,contents,role=='compiler')]
        helper=self.directory/'helper/emitter'; helper.write_bytes(b'emitter');helper.chmod(0o700)
        payload=[]
        for name,key in SEMANTIC_FILES.items():
            contents=self.records[self.base[key]][1]
            target=self.directory/'standard'/name;target.parent.mkdir(parents=True,exist_ok=True)
            target.write_bytes(contents)
            payload.append({'path':name,'bytes':len(contents),'sha256':hash(contents)})
        source=self.directory/'standard/library.rava';source.write_bytes(b'domain Library\n')
        payload.append({'path':'library.rava','bytes':source.stat().st_size,'sha256':hash(source.read_bytes())})
        self.standard_identity={'catalog_schema':1,'toolchain_version':self.base['release_version'],
                                'language_profile':self.base['language_profile'],'unicode_version':'fixture',
                                'bundle_digest':self.base['expected_standard_bundle_digest'],
                                'bridge_digest':self.base['private_bridge'],'bridge_symbol':'fixture',
                                'payload':sorted(payload,key=lambda row:row['path'])}
        self.compiled_manifest=hash(_canonical(self.standard_identity))
        self.change=lambda value:value; self.check_stdout=b'';self.reference_stdout=None;self.mutate=None
        fixture=self
        class FakeProbes(Probes):
            def _execute(self,argv,env,timeout,maximum):
                if argv[0].endswith('/emitter'):
                    source=Path(argv[1]).read_bytes(); llvm=b'; verified llvm\n'
                    Path(argv[3]).write_bytes(llvm)
                    result={'schema':'rava.catalog-qualification-input','version':1,
                            **{key:fixture.base[key] for key in ('target','language_profile',*COMMON)},
                            'standard_payload_manifest':fixture.compiled_manifest,
                            'source':{'sha256':hash(source),'bytes':len(source)},
                            'llvm':{'sha256':hash(llvm),'bytes':len(llvm)}}
                    raw=fixture.change(result)
                    stdout=raw if type(raw) is bytes else json.dumps(raw).encode()
                else:
                    stdout=fixture.check_stdout if argv[1]=='check' else fixture.reference_stdout
                if fixture.mutate: fixture.mutate(argv)
                return Result(argv,env,'/',0,None,1,stdout,b'')
        self.probes=FakeProbes(self.budget)

    def inputs(self):
        return Inputs(self.base,self.records,self.roots['release'],self.roots['helper'],
                      'emitter',hash(b'emitter'),self.roots['standard'],self.standard_identity,self.probes)

    def prepare(self,name='exact'):
        case=read_case(self.fixture,name); self.reference_stdout=case.expected if self.reference_stdout is None else self.reference_stdout
        return self.inputs().prepare(case,self.roots['stage'],{'HOME':'/private','LANG':'C'})

    def test_fixed_sources_and_outputs_are_retained_before_native_comparison(self):
        self.assertEqual(set(EXPECTED),{path.stem for path in FIXTURES.glob('*.rava')})
        prepared=self.prepare()
        self.assertEqual(prepared.case.expected,b'27021597764222980\n')
        self.assertEqual((self.directory/'stage/case.rava').read_bytes(),prepared.case.source)
        self.assertEqual(prepared.source['digest'],hash(prepared.case.source))
        self.assertEqual(prepared.llvm['digest'],hash(b'; verified llvm\n'))
        self.assertEqual(len(self.probes.results),3)
        for result in self.probes.results:
            self.assertIn(('RAVA_STANDARD_LIBRARY',self.roots['standard'].canonical),result.environment)
        native=Result(('/program',),(),'/',0,None,1,prepared.case.expected,b'consumed loader trace')
        self.assertIs(prepared.native_result(native),native)
        with self.assertRaisesRegex(CaptureError,'native output'):
            prepared.native_result(Result(('/program',),(),'/',0,None,1,b'wrong',b''))

    def test_helper_identity_hash_length_and_closed_shape_reject(self):
        base=self.base; source=row('case',b'source'); llvm=row('module.ll',b'llvm')
        valid={'schema':'rava.catalog-qualification-input','version':1,
               **{key:base[key] for key in ('target','language_profile',*COMMON)},
               'standard_payload_manifest':self.compiled_manifest,
               'source':{'sha256':source['digest'],'bytes':source['length']},
               'llvm':{'sha256':llvm['digest'],'bytes':llvm['length']}}
        changes=[lambda v:v.__setitem__('compiler','f'*64),
                 lambda v:v['source'].__setitem__('sha256','f'*64),
                 lambda v:v.__setitem__('standard_payload_manifest','e'*64),
                 lambda v:v['llvm'].__setitem__('bytes',True),
                 lambda v:v['source'].__setitem__('bytes',6.0),
                 lambda v:v['llvm'].__setitem__('bytes',-1),
                 lambda v:v.__setitem__('extra',1),
                 lambda v:v['llvm'].__setitem__('extra',1)]
        for change in changes:
            value=deepcopy(valid);change(value); before=self.budget.retained
            with self.assertRaisesRegex(CaptureError,'closed paired-input'):
                receipt(json.dumps(value).encode(),base,source,llvm,self.compiled_manifest,self.budget)
            self.assertEqual(self.budget.retained,before)
        raw=json.dumps(valid).encode(); need=4096+64*len(raw)
        exact=Budget(Limits(metadata=need));self.assertEqual(receipt(raw,base,source,llvm,self.compiled_manifest,exact),valid)
        self.assertEqual(exact.retained,need)
        with self.assertRaisesRegex(CaptureError,'metadata limit'):
            receipt(raw,base,source,llvm,self.compiled_manifest,Budget(Limits(metadata=need-1)))
        duplicate=raw[:-1]+b',"version":1}'
        with self.assertRaises(CaptureError):receipt(duplicate,base,source,llvm,self.compiled_manifest,self.budget)

    def test_failed_receipt_preserves_original_source_and_stops_before_check(self):
        self.change=lambda value:{**value,'target':'different'}
        with self.assertRaisesRegex(CaptureError,'paired-input'):self.prepare()
        self.assertEqual(len(self.probes.results),1)
        self.assertTrue((self.directory/'stage/case.rava').is_file())

    def test_existing_source_is_preserved(self):
        source=self.directory/'stage/case.rava';source.write_bytes(b'existing')
        with self.assertRaises(FileExistsError):self.prepare()
        self.assertEqual(source.read_bytes(),b'existing')
        self.assertEqual(self.probes.results,[])

    def test_source_change_after_helper_is_detected(self):
        self.mutate=lambda argv: (self.directory/'stage/case.rava').write_bytes(b'changed')
        with self.assertRaisesRegex(CaptureError,'changed'):self.prepare()
        self.assertEqual(len(self.probes.results),1)

    def test_check_and_reference_outputs_and_status_are_exact(self):
        self.check_stdout=b'unexpected'
        with self.assertRaisesRegex(CaptureError,'check output'):self.prepare()
        for result in [Result(('/tool',),(),'/',1,None,1,b'',b''),
                       Result(('/tool',),(),'/',0,'timeout',1,b'',b''),
                       Result(('/tool',),(),'/',0,None,1,b'',b'diagnostic')]:
            with self.assertRaises(CaptureError):clean(result,'reference',b'')

    def test_reference_mismatch_stops_preparation(self):
        self.reference_stdout=b'43\n'
        with self.assertRaisesRegex(CaptureError,'reference output'):self.prepare('collections')

    def test_changed_pair_or_helper_refuses_before_execution(self):
        (self.directory/'release/bin/rava').write_bytes(b'other compiler')
        with self.assertRaisesRegex(CaptureError,'paired artifact'):self.inputs()
        self.assertEqual(self.probes.results,[])

    def test_complete_standard_membership_is_bound_before_native_acceptance(self):
        self.standard_identity['payload']=[row for row in self.standard_identity['payload']
                                           if row['path'] != 'library.rava']
        self.assertEqual({row['path'] for row in self.standard_identity['payload']},set(SEMANTIC_FILES))
        with self.assertRaisesRegex(CaptureError,'paired-input'):self.prepare()
        self.assertEqual(len(self.probes.results),1)

    def test_complete_standard_object_fields_are_bound(self):
        self.standard_identity['unicode_version']='changed metadata'
        with self.assertRaisesRegex(CaptureError,'paired-input'):self.prepare()
        self.assertEqual(len(self.probes.results),1)

    def test_standard_nonsemantic_file_change_refuses_before_helper(self):
        (self.directory/'standard/library.rava').write_bytes(b'changed source')
        with self.assertRaisesRegex(CaptureError,'Standard file'):self.prepare()
        self.assertEqual(self.probes.results,[])

    def test_all_standard_rows_remain_observed_after_helper(self):
        self.mutate=lambda argv:(self.directory/'standard/library.rava').write_bytes(b'changed source')
        with self.assertRaisesRegex(CaptureError,'changed'):self.prepare()
        self.assertEqual(len(self.probes.results),1)

    def test_standard_rows_require_exact_lengths_membership_and_semantic_files(self):
        original=deepcopy(self.standard_identity)
        mutations=[lambda v:v.__setitem__('payload',[]),
                   lambda v:v['payload'].append(v['payload'][-1]),
                   lambda v:v['payload'][0].__setitem__('bytes',True),
                   lambda v:v['payload'][0].__setitem__('bytes',-1),
                   lambda v:v['payload'].pop(0)]
        for mutate in mutations:
            self.standard_identity=deepcopy(original);mutate(self.standard_identity)
            with self.subTest(identity=self.standard_identity),self.assertRaises(CaptureError):self.inputs()
        self.assertEqual(self.probes.results,[])


if __name__=='__main__':unittest.main()
