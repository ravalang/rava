"""Explicit live setup pins all roots through pending publication and failure."""
from contextlib import ExitStack
from pathlib import Path
from types import SimpleNamespace as Record
import tempfile
import unittest
from unittest.mock import patch

from configuration_host.bounds import Budget,CaptureError
from configuration_host import qualification_live as live
from configuration_host.probe import Probes
from configuration_host.qualification_live import PATHS,_same_facts,_validate,run


class LiveTests(unittest.TestCase):
    def setUp(self):
        self.stack=ExitStack();self.addCleanup(self.stack.close)
        self.directory=Path(self.stack.enter_context(tempfile.TemporaryDirectory()))
        self.budget=Budget();self.probes=Probes(self.budget)
        paths={key:str(self.directory/key) for key in PATHS}
        for key,value in paths.items():
            if key!='destination':Path(value).mkdir()
        entries={key:key for key in ('cc','ld','tapi','inspector','lto')}
        for name in entries.values():(Path(paths['tool'])/name).write_bytes(name.encode())
        self.options={'target':'aarch64-apple-darwin','profile':'development','paths':paths,'entries':entries,
                      'helper_entry':'helper','provenance':{'source':'1'*40,'build_command':['cargo','build'],'helper_sha256':'2'*64},
                      'regressions':{'status':'passed','checks':['entry-substitution','candidate-appearance']},'image':None}
        self.events=[];self.fail=False;self.pins=[];self.expected_facts={'observed':'host'}
        outer=self
        class Loaded:
            def __init__(self,target,base,release):
                self.base={'target':target};self.records={};self.standard_identity={}
                self.base_root=base;self.release_root=release
                outer.pins.extend((base,release));outer.events.append('loaded')
            def verify(self):
                self.base_root.verify_root();self.release_root.verify_root()
        class Inputs:
            def __init__(self,base,records,release,helper,entry,digest,standard,identity,probes):
                self.base=base;self.release=release;self.helper=helper;self.standard=standard;self.probes=probes
                outer.assertEqual(entry,'helper');outer.assertEqual(digest,'2'*64)
                outer.pins.extend((helper,standard));outer.events.append('inputs')
        class Qualification:
            def __init__(self,inputs,fixtures,stages,bindings,tool,sdk,resource,entries,*rest):
                self.roots=stages;self.inputs=inputs;self.profile=rest[-1]
                outer.pins.extend((fixtures,tool,sdk,resource,*stages.values()))
                self._verify();outer.assertIn('δ',stages['relocation'].canonical)
                outer.assertEqual([binding.role for binding in bindings],['tool','sysroot','resource'])
                outer.assertEqual(set(entries),set(outer.options['entries']))
            def _verify(self):
                for root in outer.pins:root.verify_root()
            def run(self):
                outer.events.append('run');self._verify()
                (Path(self.roots['exact'].canonical)/'retained-failure.rava').write_bytes(b'fixture')
                if outer.fail:raise CaptureError('injected native failure')
                return self
        def compose(qualification,loaded,facts,regressions,provenance):
            self.events.append('compose');qualification._verify();loaded.verify()
            self.assertEqual(facts,self.expected_facts)
            self.assertIs(provenance,self.options['provenance'])
            return Record(assembly=object(),row=object(),checks={},inventories=[])
        def publish(assembly,row,checks,inventories,provenance,probes,destination,verify):
            self.events.append('publish');verify()
            self.assertFalse(Path(destination).exists())
            Path(destination).mkdir();verify()
            return {'status':'pending-review','digest':'3'*64,'length':123}
        module='configuration_host.qualification_live.'
        for name,value in (('Loaded',Loaded),('Inputs',Inputs),('MacQualification',Qualification),
                           ('LinuxQualification',Qualification),('compose',compose),('publish',publish),
                           ('ActiveCache',lambda:object()),('CacheFamily',lambda *args:object()),
                           ('facts',lambda *args:dict(self.expected_facts))):
            self.stack.enter_context(patch(module+name,value))

    def execute(self):return run(self.options,self.budget,self.probes,self.events.append)

    def test_mac_sequence_pins_every_input_until_pending_publication(self):
        result=self.execute()
        self.assertEqual(result['status'],'pending-review')
        self.assertEqual(self.events,['roots-pinned','loaded','inputs','paired-inputs-checked','cache-captured',
                                      'run','five-stages-settled','compose','pending-row-composed','publish','pending-pack-published'])
        self.assertTrue(all(root.fd is None for root in self.pins))
        self.assertTrue((Path(self.options['paths']['stages'])/'relocation-δ').is_dir())

    def test_linux_sequence_joins_explicit_inspections_and_skips_cache(self):
        self.options['target']='aarch64-unknown-linux-gnu'
        self.options['entries']={key:key for key in ('cc','ld','inspector','loader')}
        (Path(self.options['paths']['tool'])/'loader').write_bytes(b'loader')
        self.options['image']={'image':{'Id':'sha256:'+'4'*64,'Architecture':'arm64','Os':'linux'},
                               'container':{'Image':'sha256:'+'4'*64}}
        self.execute();self.assertNotIn('cache-captured',self.events)
        self.options['image']['container']['Image']='sha256:'+'5'*64
        with self.assertRaisesRegex(CaptureError,'differs from the selected'):self.execute()

    def test_failed_native_stage_remains_and_composition_never_starts(self):
        self.fail=True
        with self.assertRaisesRegex(CaptureError,'injected native failure'):self.execute()
        self.assertNotIn('compose',self.events)
        self.assertFalse(Path(self.options['paths']['destination']).exists())
        self.assertEqual((Path(self.options['paths']['stages'])/'exact/retained-failure.rava').read_bytes(),b'fixture')
        self.assertTrue(all(root.fd is None for root in self.pins))

    def test_existing_stage_is_preserved(self):
        target=Path(self.options['paths']['stages'])/'exact';target.mkdir();(target/'saved').write_bytes(b'saved')
        with self.assertRaises(FileExistsError):self.execute()
        self.assertEqual((target/'saved').read_bytes(),b'saved')
        self.assertNotIn('run',self.events)

    def test_invalid_explicit_inputs_refuse_before_pinning_or_creation(self):
        for key,value in (('profile',''),('target','wrong'),('helper_entry','../helper')):
            old=self.options[key];self.options[key]=value
            with self.subTest(key=key),self.assertRaises(CaptureError):self.execute()
            self.options[key]=old
        self.options['paths']['base']='relative'
        with self.assertRaises(CaptureError):self.execute()
        self.assertEqual(self.events,[])

    def test_setup_admission_precedes_host_io(self):
        self.budget.limits.metadata=1
        with self.assertRaisesRegex(CaptureError,'metadata limit'):self.execute()
        self.assertEqual(self.events,[])
        self.assertEqual(list(Path(self.options['paths']['stages']).iterdir()),[])

    def test_oversized_text_refuses_before_utf8_encoding(self):
        for name in ('path','absolute','_text'):
            original=getattr(live,name)
            def checked(value,original=original):
                self.assertLessEqual(len(value),4096,'oversized text reached a UTF-8 helper')
                return original(value)
            self.stack.enter_context(patch.object(live,name,checked))
        for selected in ('entry','helper','argument','root'):
            self.options['entries']['cc']='cc';self.options['helper_entry']='helper'
            self.options['provenance']['build_command']=['cargo','build']
            self.options['paths']['base']=str(self.directory/'base')
            value='a'*4097
            if selected=='entry':self.options['entries']['cc']=value
            elif selected=='helper':self.options['helper_entry']=value
            elif selected=='argument':self.options['provenance']['build_command'][0]=value
            else:self.options['paths']['base']=value
            with self.subTest(selected=selected),self.assertRaisesRegex(CaptureError,'scalar bound'):
                self.execute()
        self.assertEqual(self.events,[])

    def test_host_fact_recheck_releases_its_temporary_owner(self):
        def measured(target,budget,image):
            budget.record(2048);return {'version':'one'}
        with patch('configuration_host.qualification_live.facts',measured):
            _same_facts({'version':'one'},'target',self.budget,None)
            self.assertEqual((self.budget.retained,self.budget.records),(0,0))
            with self.assertRaisesRegex(CaptureError,'facts changed'):
                _same_facts({'version':'two'},'target',self.budget,None)
            self.assertEqual((self.budget.retained,self.budget.records),(0,0))


if __name__=='__main__':unittest.main()
