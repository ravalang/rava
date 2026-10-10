"""Base pairing and host rows retain exact role and qualification identities."""
import copy
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from types import SimpleNamespace

from configuration_catalog import _canonical
from configuration_host.bounds import Budget, CaptureError
from configuration_host.catalog_assembly import Assembly, CHECKS, COMMON, Data, _tool_files, searches
from configuration_host.catalog_objects import encode, measure
from configuration_host.bounds import Limits
from test_configuration_driver import Fixture


FIXTURES = Path(__file__).resolve().parents[1] / 'fixtures/configuration'


def base_inputs(target):
    catalog = json.loads((FIXTURES / 'catalog.json').read_bytes())
    row = next(row for row in catalog['rows'] if row['target'] == target)
    compiler = next(row['compiler_artifact'] for row in catalog['releases'] if row['target'] == target)
    artifacts = {'compiler':compiler, 'runtime':row['toolchain']['runtime'],
                 'reference':row['toolchain']['reference_runner']}
    selected = {catalog[key] for key in ('compiler','core_catalog','private_bridge','expected_standard_bundle_digest')}
    selected.update(artifacts.values())
    index = {'schema':'rava.base-release-inputs','version':1,'target':target,
             **{key:catalog[key] for key in (*COMMON,'language_profile')},'artifacts':artifacts,
             'objects':[row for row in catalog['objects'] if row['digest'] in selected]}
    records = {}
    for record in index['objects']:
        data = (FIXTURES / 'objects' / record['digest']).read_bytes()
        records[record['digest']] = (record['kind'],data,json.loads(data))
    return index, records


def outcomes(row):
    return {key:{'schema':'rava.host-qualification-check','version':1,'target':row.target,
                 'profile':row.profile,'key':key,'status':'passed',
                 'toolchain_digest':row.toolchain_digest,'compiler_artifact':row.compiler_artifact,
                 'details':{'fixture':'synthetic composition test'}} for key in CHECKS}


class CatalogAssemblyTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(); self.addCleanup(self.temporary.cleanup)
        self.budget = Budget(); self.assembly = Assembly(self.budget)

    def test_large_loader_table_is_borrowed_and_encoding_overlap_is_exact(self):
        rows = [{'path':f'bin/tool-{index:05}', 'length':1, 'digest':'0'*64, 'executable':True}
                for index in range(4000)]
        root = SimpleNamespace(files={row['path']:row for row in rows},aliases={},searches={})
        loader = Data(root,{'role':'loader','files':rows,'aliases':[],'searches':[]})
        reused = _tool_files(SimpleNamespace(tool=root),loader)
        self.assertIs(reused,rows)
        value = {'files':reused}
        length,scratch = measure(value,64*1024*1024)
        bound = 64 + 2*length + scratch
        exact = Budget(Limits(metadata=bound))
        encoded = encode(value,exact)
        self.assertEqual(exact.peak,bound)
        self.assertEqual(encoded.data,_canonical(value))
        with self.assertRaisesRegex(CaptureError,'metadata limit'):
            encode(value,Budget(Limits(metadata=bound-1)))

    def test_query_order_uses_canonical_unicode_and_escaped_names(self):
        rows = [{'directory':'lib','query':{'file':name},'candidates':[]}
                for name in ('é','z','"quoted','normal')]
        rows.sort(key=lambda row: (row['directory'], _canonical(row['query'])))
        searches(rows,self.budget)
        self.assertLess([row['query']['file'] for row in rows].index('é'),
                        [row['query']['file'] for row in rows].index('z'))
        with self.assertRaisesRegex(CaptureError,'sorted and unique'):
            searches(sorted(rows,key=lambda row: row['query']['file']),self.budget)
        with self.assertRaisesRegex(CaptureError,'metadata limit'):
            searches(rows,Budget(Limits(metadata=16*1024-1)))
        searches(rows,Budget(Limits(metadata=16*1024)))

    def test_duplicate_alias_or_query_cannot_replace_another_captured_row(self):
        for kind in ('aliases','searches'):
            def duplicate(f,c,data,facts,prerequisites):
                root = f.roots['tool']
                if kind == 'aliases':
                    for name in ('alias-one','alias-two'):
                        (f.paths['tool']/name).symlink_to('bin/clang')
                        root.capture_file(name)
                else:
                    for name in ('missing-one','missing-two'):
                        root.capture_search('bin',{'file':name})
                data['loader'].record.update(root.record(f.target,'loader'))
                rows = data['loader'].record[kind]
                self.assertGreaterEqual(len(rows),2)
                rows[1] = rows[0]
            self.assembly = Assembly(self.budget)
            with self.subTest(kind=kind), self.assertRaisesRegex(CaptureError,'sorted and unique'):
                self.capture(change=duplicate)

    def capture(self, profile='development', change=None):
        folder = Path(self.temporary.name) / str(len(list(Path(self.temporary.name).iterdir()))); folder.mkdir()
        fixture = Fixture(folder, self.budget); self.addCleanup(fixture.close)
        fixture.driver.profile = profile
        captured = fixture.driver.capture()
        index, records = base_inputs(fixture.target)
        if fixture.target not in self.assembly.bases:
            self.assembly.base(index, records)
        data = {name:Data(fixture.roots[key],fixture.roots[key].record(fixture.target,name))
                for name,key in [('sysroot','sdk'),('resource','resource'),('loader','tool')]}
        facts = {'architecture':'aarch64','os':{'name':'macos','version':'fixture','build':'fixture'},
                 'abi':{'family':'darwin','version':'fixture'},'image':None}
        prerequisites = [{'key':'loader','kind':'loader','names':['/captured/fixture'],
                          'version':None,'inventory':'loader'}]
        if change:
            change(fixture,captured,data,facts,prerequisites)
        return self.assembly.captured_row(captured,data,facts,prerequisites)

    def test_two_profiles_have_separate_actual_evidence_and_exact_shared_bases(self):
        first = self.capture()
        second = self.capture('release')
        one = self.assembly.qualify(first,outcomes(first),'maintainer','reviewer')
        two = self.assembly.qualify(second,outcomes(second),'maintainer','reviewer')
        self.assertNotEqual(one,two)
        encoded = self.assembly.finish()
        catalog = json.loads(encoded.data)
        self.assertEqual(encoded.data,_canonical(catalog))
        self.assertEqual([row['profile'] for row in catalog['rows']],['development','release'])
        checks = [json.loads(self.assembly.objects.values[row['qualification']].data)['checks'] for row in catalog['rows']]
        self.assertTrue(all(len(values)==7 for values in checks))
        self.assertTrue(set(v['evidence_digest'] for v in checks[0]).isdisjoint(v['evidence_digest'] for v in checks[1]))
        for identity,(kind,original,_) in base_inputs(first.target)[1].items():
            self.assertEqual(self.assembly.objects.values[identity].data,original)
            self.assertEqual(self.assembly.objects.values[identity].kind,kind)

    def test_paired_base_semantic_difference_rejects(self):
        self.assembly.base(*base_inputs('aarch64-apple-darwin'))
        index, records = base_inputs('aarch64-unknown-linux-gnu')
        index['language_profile'] += '-changed'
        with self.assertRaisesRegex(CaptureError,'semantic identities differ'):
            self.assembly.base(index,records)

    def test_base_noncanonical_preimage_and_role_substitution_reject(self):
        for mutation in ('bytes','role'):
            with self.subTest(mutation=mutation):
                assembly = Assembly(Budget()); index, records = base_inputs('aarch64-apple-darwin')
                identity = index['compiler']; kind,data,value = records[identity]
                records[identity] = (kind,data+b' ',value) if mutation=='bytes' else ('artifact',data,value)
                with self.assertRaises(CaptureError): assembly.base(index,records)

    def test_loader_mirror_foreign_role_and_changed_capture_reject(self):
        changes = [lambda f,c,d,fa,p: d['loader'].record['files'].pop(),
                   lambda f,c,d,fa,p: d['loader'].record.update(role='library'),
                   lambda f,c,d,fa,p: d['sysroot'].record['files'].__setitem__(0,{**d['sysroot'].record['files'][0],'length':0}),
                   lambda f,c,d,fa,p: p[0].update(inventory='resource'),
                   lambda f,c,d,fa,p: (f.paths['tool']/'bin/clang').write_bytes(b'changed')]
        for index,change in enumerate(changes):
            with self.subTest(change=index):
                self.assembly = Assembly(self.budget)
                with self.assertRaises(CaptureError): self.capture(change=change)

    def test_all_checks_success_and_exact_row_binding_are_required(self):
        row = self.capture()
        for mutation in ('missing','failed','profile','chain','compiler'):
            values = outcomes(row)
            if mutation=='missing': values.pop('native')
            else:
                key,value = {'failed':('status','failed'),'profile':('profile','release'),
                             'chain':('toolchain_digest','0'*64),'compiler':('compiler_artifact','0'*64)}[mutation]
                values['compiler-identity'][key] = value
            with self.subTest(mutation=mutation), self.assertRaises(CaptureError):
                self.assembly.qualify(row,values,'maintainer','reviewer')
        with self.assertRaisesRegex(CaptureError,'maintainer and reviewer identities'):
            self.assembly.qualify(row,outcomes(row),'ravalang','')
        row.toolchain['runtime'] = '0'*64
        with self.assertRaisesRegex(CaptureError,'changed before qualification'):
            self.assembly.qualify(row,outcomes(row),'maintainer','reviewer')

    def test_unqualified_and_unreachable_objects_prevent_finish(self):
        row = self.capture()
        with self.assertRaisesRegex(CaptureError,'qualified rows'):
            self.assembly.finish()
        self.assembly.qualify(row,outcomes(row),'maintainer','reviewer')
        self.assembly.objects.evidence(b'unused evidence')
        with self.assertRaisesRegex(CaptureError,'unreachable'):
            self.assembly.finish()


if __name__ == '__main__': unittest.main()
