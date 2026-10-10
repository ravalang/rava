"""Selected driver capture composes real pinned files with retained expansions."""
from contextlib import ExitStack
import copy
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from configuration_host.bounds import Budget, CaptureError, Limits
from configuration_host.driver import Binding, Driver
from configuration_host.inventory import Root
from configuration_host.probe import Probes, Result
from configuration_catalog import _canonical


class Fixture:
    def __init__(self, folder, budget=None, framework=False, mutate=None, linux=False, same_root=False):
        self.stack = ExitStack()
        self.budget = budget or Budget()
        folder = Path(folder).resolve()
        self.paths = {name: folder / name for name in ('tool', 'sdk', 'resource', 'private')}
        for directory in self.paths.values(): directory.mkdir(exist_ok=True)
        files = {'tool': ('bin/clang', 'bin/ld', 'lib/libLTO.dylib'),
                 'sdk': ('SDKSettings.json', 'usr/lib/libiconv.tbd', 'usr/lib/libSystem.tbd'),
                 'resource': ('lib/runtime.a',)}
        self.linux = linux
        self.target = 'aarch64-unknown-linux-gnu' if linux else 'aarch64-apple-darwin'
        if linux:
            files['sdk'] = tuple('usr/lib/lib'+name+'.a' for name in ('dl','pthread','m','rt','util','gcc','gcc_s','c')) + ('usr/lib/crt1.o','usr/lib/loader')
        if framework:
            files['sdk'] += ('System/Library/Frameworks/AppKit.framework/Versions/A/AppKit.tbd',)
        for root, names in files.items():
            for name in names:
                p = self.paths[root] / name
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text(name + '\n')
                if root == 'tool' and name.startswith('bin/'): p.chmod(0o755)
        if framework:
            base = self.paths['sdk'] / 'System/Library/Frameworks/AppKit.framework'
            (base / 'Versions/Current').symlink_to('A')
            (base / 'AppKit.tbd').symlink_to('Versions/Current/AppKit.tbd')
        self.roots = {name: self.stack.enter_context(Root(path, self.budget))
                      for name, path in self.paths.items() if name != 'private'}
        if same_root:
            import shutil
            shutil.copytree(self.paths['tool']/'bin', self.paths['sdk']/'bin')
            self.paths['tool'] = self.paths['sdk']
            self.roots['tool'] = self.stack.enter_context(Root(self.paths['sdk'], self.budget))
        self.roots['tool'].capture_file('bin/clang')
        if linux: self.roots['tool'].capture_file('bin/ld')
        self.slots = {key: str(self.paths['private'] / name) for key, name in
                      [('source', 'module.ll'), ('object', 'module.o'), ('runtime', 'runtime.a'), ('output', 'program')]}
        self.private = {key: str(self.paths['private'] / key) for key in ('home', 'temporary', 'tools')}
        for p in self.private.values(): Path(p).mkdir(exist_ok=True)
        self.framework, self.mutate = framework, mutate
        fixture = self
        class RecordedProbes(Probes):
            def _execute(self, argv, environment, timeout, maximum):
                if '--help' in argv:
                    output = b'-nostdlib Only use explicit directories\n' if argv[0].endswith('/bin/ld') else b'--no-default-config Disable default configuration files\n'
                    return Result(argv, environment, '/', 0, None, 1, output, b'')
                compile = '-c' in argv
                row = fixture.compile() if compile else fixture.link(any(a.startswith('-F') for a in argv))
                if fixture.mutate: fixture.mutate(row, compile, argv)
                raw = (' ' + ' '.join(json.dumps(v) for v in row) + '\n').encode()
                return Result(argv, environment, '/', 0, None, 1, b'', raw)
        self.probes = RecordedProbes(self.budget)
        self.driver = Driver([Binding(self.roots['tool'], 'tool'), Binding(self.roots['sdk'], 'sysroot'), Binding(self.roots['resource'], 'resource')],
                             self.roots['tool'], 'bin/clang', self.roots['sdk'], self.roots['resource'],
                             self.target, 'development', self.slots, self.private, self.probes,
                             linker='bin/ld' if linux else None)

    def close(self): self.stack.close()
    def __enter__(self): return self
    def __exit__(self, *_): self.close()

    def compile(self):
        if self.linux:
            return [str(self.paths['tool']/'bin/clang'), '-cc1', '-triple', self.target,
                    '-resource-dir', str(self.paths['resource']), '-fdebug-compilation-dir=/',
                    '-o', self.slots['object'], '-x', 'ir', self.slots['source']]
        return [str(self.paths['tool'] / 'bin/clang'), '-cc1', '-triple', 'arm64-apple-macosx27.0.0',
                '-resource-dir', str(self.paths['resource']), '-isysroot', str(self.paths['sdk']),
                '-fdepfile-entry=' + str(self.paths['sdk'] / 'SDKSettings.json'),
                '-fdebug-compilation-dir=/', '-o', self.slots['object'], '-x', 'ir', self.slots['source']]

    def link(self, frameworks):
        if self.linux:
            return [str(self.paths['tool']/'bin/ld'), '-m','aarch64linux', '-nostdlib',
                    '-dynamic-linker',str(self.paths['sdk']/'usr/lib/loader'),
                    str(self.paths['sdk']/'usr/lib/crt1.o'),
                    '-L'+str(self.paths['sdk']/'usr/lib'), '-L'+str(self.paths['sdk']/'usr/local/lib'),
                    '-o',self.slots['output'],self.slots['object'],self.slots['runtime'],
                    *['-l'+name for name in ('dl','pthread','m','rt','util','gcc','gcc_s','c')]]
        args = [str(self.paths['tool'] / 'bin/ld'), '-arch', 'arm64', '-platform_version', 'macos', '27.0.0', '27.0',
                '-syslibroot', str(self.paths['sdk']), '-lto_library', str(self.paths['tool'] / 'lib/libLTO.dylib'),
                '-o', self.slots['output'], self.slots['object'], self.slots['runtime'],
                '-liconv', '-Z', '-L' + str(self.paths['sdk'] / 'usr/lib'), '-L' + str(self.paths['sdk'] / 'usr/local/lib'), '-lSystem',
                str(self.paths['resource'] / 'lib/runtime.a')]
        if self.framework: args.extend(['-framework', 'AppKit'])
        if frameworks: args.extend(['-F' + str(self.paths['sdk'] / v) for v in ('Library/Frameworks', 'System/Library/Frameworks')])
        return args

    def records(self):
        tool = self.roots['tool']
        return {tool: {'schema': 'rava.native-tool-inventory', 'version': 1, 'target': self.target,
                       'files': [tool.files[k] for k in sorted(tool.files)], 'entry': 'bin/clang', 'key': 'cc', 'data': []},
                **{self.roots[name]: self.roots[name].record(self.target, role)
                   for name, role in [('sdk', 'sysroot'), ('resource', 'resource')]}}


class SelectedDriverTests(unittest.TestCase):
    def setUp(self): self.temporary = tempfile.TemporaryDirectory()
    def tearDown(self): self.temporary.cleanup()
    def fixture(self, **kwargs): return Fixture(self.temporary.name, **kwargs)

    def test_fixed_configuration_targets_slots_environment_and_sealed_searches(self):
        with self.fixture() as f:
            result = f.driver.capture()
            self.assertEqual(len(f.probes.results), 3)
            self.assertEqual(result.settings['profile'], 'development')
            self.assertEqual(result.settings['native_abi'], 1)
            self.assertEqual(result.settings['llvm'], {'source_filename':'rava','debug':'none'})
            self.assertEqual(result.settings['path_remapping'], [])
            for probe in f.probes.results[1:]:
                self.assertEqual(probe.arguments[1:3], ('--no-default-config', '--target=aarch64-apple-darwin'))
                self.assertEqual(probe.cwd, '/')
                self.assertEqual(probe.environment, tuple(sorted(f.driver.environment.items())))
            records = f.records()
            canonical = result.canonical_settings(records)
            sdk_digest = hashlib.sha256(_canonical(records[f.roots['sdk']])).hexdigest()
            self.assertEqual(canonical['environment'][4], {'name': 'SDKROOT', 'value': {'inventory_path': {'inventory': sdk_digest, 'path': ''}}})
            self.assertEqual(canonical['compile']['arguments'][:2], [{'literal':'--no-default-config'}, {'literal':'--target=aarch64-apple-darwin'}])
            self.assertEqual(set(result.sdk_seeds), {'usr/lib/libiconv.tbd', 'usr/lib/libSystem.tbd'})
            searches = list(f.roots['sdk'].searches.values())
            self.assertEqual(len(searches), 4)
            self.assertEqual([r['candidates'] for r in searches if r['directory']=='usr/local/lib'], [[], []])
            self.assertFalse(any(a.get('prefixed_directory',{}).get('prefix') == '-F' for a in canonical['link']['arguments']))

    def test_completed_searches_keep_canonical_unicode_query_order(self):
        with self.fixture() as f:
            captured = f.driver.capture()
            for name in ('é', 'z', '\"quoted'):
                f.roots['sdk'].capture_search('usr/lib', {'file': name})
            records = f.records()
            captured.canonical_settings(records)
            rows = records[f.roots['sdk']]['searches']
            rows.sort(key=lambda row: (row['directory'], next(iter(row['query'].items()))))
            with self.assertRaisesRegex(CaptureError, 'namespace rows'):
                captured.canonical_settings(records)

    def test_retained_apple_clang_expansions_map_to_the_same_profile(self):
        fixture=json.loads((Path(__file__).parent/'fixtures/configuration-host/macos-driver.json').read_text())
        with self.fixture() as f:
            runtime=f.paths['resource']/'lib/darwin/libclang_rt.osx.a'
            runtime.parent.mkdir(parents=True)
            runtime.write_bytes(b'resource runtime')
            original=f.probes._execute
            def expand(argv, environment, timeout, maximum):
                if '--help' in argv: return original(argv,environment,timeout,maximum)
                raw=fixture['compile' if '-c' in argv else 'link']
                bindings={**{name:str(value) for name,value in f.paths.items()}, **f.slots}
                for name,value in bindings.items(): raw=raw.replace('{{'+name+'}}',value)
                return Result(argv,environment,'/',0,None,1,b'',raw.encode())
            f.probes._execute=expand
            capture=f.driver.capture()
            canonical=capture.canonical_settings(f.records())
            self.assertEqual(canonical['target'],fixture['target'])
            self.assertEqual(canonical['driver_commands'][0]['commands'][0]['arguments'][0],{'literal':'-cc1'})
            self.assertIn('lib/darwin/libclang_rt.osx.a',f.roots['resource'].files)

    def test_framework_roots_are_added_once_and_versions_aliases_retained(self):
        with self.fixture(framework=True) as f:
            result = f.driver.capture()
            self.assertEqual(len(f.probes.results), 4)
            self.assertTrue(any(seed.endswith('Versions/A/AppKit.tbd') for seed in result.sdk_seeds))
            self.assertIn('System/Library/Frameworks/AppKit.framework/Versions/Current', f.roots['sdk'].aliases)
            result.canonical_settings(f.records())

    def test_framework_binary_without_a_stub_is_captured(self):
        with self.fixture(framework=True) as f:
            base=f.paths['sdk']/'System/Library/Frameworks/AppKit.framework'
            (base/'AppKit.tbd').unlink()
            (base/'Versions/A/AppKit.tbd').unlink()
            (base/'Versions/A/AppKit').write_bytes(b'framework binary')
            (base/'AppKit').symlink_to('Versions/Current/AppKit')
            result=f.driver.capture()
            self.assertIn('System/Library/Frameworks/AppKit.framework/Versions/A/AppKit',f.roots['sdk'].files)
            result.canonical_settings(f.records())

    def test_framework_rediscovery_cannot_change_other_arguments(self):
        def change(row, compile, argv):
            if any(a.startswith('-F') for a in argv): row.append('-undefined')
        with self.fixture(framework=True, mutate=change) as f, self.assertRaisesRegex(CaptureError, 'changed other'):
            f.driver.capture()

    def test_configuration_suppression_requires_the_exact_supported_option(self):
        for help_text in [b'--no-default-config-file something else', b'no option listed']:
            with self.subTest(help_text=help_text), tempfile.TemporaryDirectory() as folder:
                with Fixture(folder) as f:
                    f.probes._execute=lambda argv,env,t,m: Result(argv,env,'/',0,None,1,help_text,b'')
                    with self.assertRaisesRegex(CaptureError,'configuration-file suppression'): f.driver.capture()
                    self.assertEqual(len(f.probes.results),1)

    def test_target_selectors_must_be_present_unique_and_matching(self):
        mutations = [lambda row: row.__setitem__(row.index('-triple')+1, 'x86_64-apple-macosx27.0'),
                     lambda row: row.extend(['-triple','arm64-apple-macosx27.0']),
                     lambda row: row.remove('-triple')]
        for mutate in mutations:
            with self.subTest(mutate=mutate), tempfile.TemporaryDirectory() as folder:
                with Fixture(folder, mutate=lambda r,c,a: mutate(r) if c else None) as f, self.assertRaises(CaptureError):
                    f.driver.capture()
        for selector, value in [('-arch','x86_64'),('-platform_version','ios')]:
            with self.subTest(selector=selector), tempfile.TemporaryDirectory() as folder:
                def mutate(row, compile, argv):
                    if not compile: row[row.index(selector)+1]=value
                with Fixture(folder, mutate=mutate) as f, self.assertRaises(CaptureError): f.driver.capture()

    def test_ambient_unknown_and_extra_search_inputs_reject(self):
        for extra in [['--new-path=/unselected'],['/unselected/library.a'],['-L/unselected'],['-L'+str(Path(self.temporary.name).resolve()/'sdk/usr/lib')]]:
            with self.subTest(extra=extra), tempfile.TemporaryDirectory() as folder:
                with Fixture(folder, mutate=lambda r,c,a: r.extend(extra) if not c else None) as f, self.assertRaises(CaptureError):
                    f.driver.capture()

    def test_capture_detects_namespace_changes_after_expansion(self):
        with self.fixture() as f:
            result = f.driver.capture()
            (f.paths['sdk']/'usr/lib/libiconv.a').write_bytes(b'new candidate')
            with self.assertRaisesRegex(CaptureError, 'namespace changed'):
                result.canonical_settings(f.records())

    def test_missing_library_and_implicit_search_policy_reject(self):
        with self.fixture() as f:
            (f.paths['sdk']/'usr/lib/libiconv.tbd').unlink()
            with self.assertRaisesRegex(CaptureError, 'no supported'): f.driver.capture()
        with tempfile.TemporaryDirectory() as folder:
            with Fixture(folder, mutate=lambda r,c,a: r.remove('-Z') if not c else None) as f:
                with self.assertRaisesRegex(CaptureError,'suppress'): f.driver.capture()

    def test_completed_inventory_must_match_target_role_and_rows(self):
        with self.fixture() as f:
            captured = f.driver.capture()
            for alter in [lambda r:r.__setitem__('target','other'), lambda r:r.__setitem__('role','resource'), lambda r:r['files'].pop()]:
                records = {root: copy.deepcopy(record) for root,record in f.records().items()}
                alter(records[f.roots['sdk']])
                with self.assertRaises(CaptureError): captured.canonical_settings(records)

    def test_completed_tool_entry_and_key_retain_the_probed_driver(self):
        with self.fixture() as f:
            captured=f.driver.capture()
            for field, value in [('entry','bin/ld'),('key','other')]:
                records={root:copy.deepcopy(record) for root,record in f.records().items()}
                records[f.roots['tool']][field]=value
                with self.assertRaisesRegex(CaptureError,'selected driver'):
                    captured.canonical_settings(records)

    def test_relocation_preserves_canonical_profile(self):
        with self.fixture() as f:
            first=f.driver.capture(); expected=first.canonical_settings(f.records())
        with tempfile.TemporaryDirectory() as folder:
            with Fixture(folder) as f:
                second=f.driver.capture(); actual=second.canonical_settings(f.records())
        self.assertEqual(actual, expected)

    def test_combined_metadata_exact_boundary_and_hash_budget(self):
        with self.fixture() as f:
            captured=f.driver.capture();captured.canonical_settings(f.records());peak=f.budget.peak
        with self.fixture(budget=Budget(Limits(metadata=peak))) as f:
            captured=f.driver.capture();captured.canonical_settings(f.records())
        with self.assertRaisesRegex(CaptureError,'metadata'):
            with self.fixture(budget=Budget(Limits(metadata=peak-1))) as f:
                captured=f.driver.capture();captured.canonical_settings(f.records())
        with self.fixture() as f:
            captured=f.driver.capture();records=f.records();f.budget.limits.hash_work=f.budget.hashed
            with self.assertRaisesRegex(CaptureError,'hash-work'): captured.canonical_settings(records)

class LinuxDriverTests(unittest.TestCase):
    setUp = SelectedDriverTests.setUp
    tearDown = SelectedDriverTests.tearDown
    fixture = SelectedDriverTests.fixture

    def test_linux_combined_storage_and_missing_library_boundaries(self):
        with self.fixture(linux=True) as f:
            capture=f.driver.capture();capture.canonical_settings(f.records());peak=f.budget.peak
        with self.fixture(linux=True,budget=Budget(Limits(metadata=peak))) as f:
            capture=f.driver.capture();capture.canonical_settings(f.records())
        with self.assertRaisesRegex(CaptureError,'metadata'):
            with self.fixture(linux=True,budget=Budget(Limits(metadata=peak-1))) as f:
                capture=f.driver.capture();capture.canonical_settings(f.records())
        with self.fixture(linux=True) as f:
            (f.paths['sdk']/'usr/lib/libdl.a').unlink()
            with self.assertRaisesRegex(CaptureError,'no supported captured library'): f.driver.capture()
    def test_linux_fixed_linker_environment_and_library_candidates(self):
        with self.fixture(linux=True) as f:
            capture = f.driver.capture()
            settings = capture.canonical_settings(f.records())
            self.assertEqual(len(f.probes.results), 4)
            self.assertNotIn('SDKROOT', f.driver.environment)
            self.assertNotIn('SDKROOT', [r['name'] for r in settings['environment']])
            self.assertEqual(settings['link']['arguments'][-1], {'literal':'-Wl,-nostdlib'})
            linker = settings['link']['arguments'][-2]['prefixed_path']
            self.assertEqual(linker['prefix'], '--ld-path=')
            self.assertEqual({k:v for k,v in linker.items() if k != 'prefix'}, settings['driver_commands'][1]['commands'][0]['executable'])
            self.assertEqual(len(f.roots['sdk'].searches), 16)
            self.assertIn({'inventory':f.roots['sdk'],'path':'usr/lib/crt1.o'}, capture.link_seeds)
            self.assertIn({'inventory':f.roots['sdk'],'path':'usr/lib/loader'}, capture.link_seeds)
            self.assertEqual(capture.sdk_seeds, ())

    def test_linux_same_physical_root_retains_distinct_inventory_roles(self):
        with self.fixture(linux=True, same_root=True) as f:
            capture = f.driver.capture()
            self.assertEqual(f.roots['tool'].canonical, f.roots['sdk'].canonical)
            self.assertIs(capture.settings['driver_commands'][1]['commands'][0]['executable']['inventory'], f.roots['tool'])
            self.assertTrue(all(v['inventory'] is f.roots['sdk'] for v in capture.link_seeds))
            capture.canonical_settings(f.records())
            with self.assertRaisesRegex(CaptureError, 'schema or role'):
                records = f.records(); records[f.roots['sdk']]['role']='resource'
                capture.canonical_settings(records)

    def test_linux_rejects_different_captured_linker_and_implicit_searches(self):
        mutations = [lambda row: row.__setitem__(0, row[0].replace('/bin/ld','/bin/clang')),
                     lambda row: row.remove('-nostdlib'), lambda row: row.append('-nostdlib'),
                     lambda row: row.extend(['-framework','AppKit']),
                     lambda row: row.__setitem__(row.index('-m')+1,'elf_x86_64'),
                     lambda row: row.__setitem__(slice(None), [v for v in row if not v.startswith('-L')])]
        for mutate in mutations:
            with self.subTest(mutate=mutate), tempfile.TemporaryDirectory() as folder:
                with Fixture(folder, linux=True, mutate=lambda row,compile,argv: None if compile else mutate(row)) as f:
                    with self.assertRaises(CaptureError): f.driver.capture()

    def test_linux_retained_actual_expansion_preserves_alias_search_order(self):
        fixture=json.loads((Path(__file__).parent/'fixtures/configuration-host/linux-driver.json').read_text())
        with self.fixture(linux=True) as f:
            (f.paths['sdk']/'lib').symlink_to('usr/lib')
            for name in ['aarch64-linux-gnu/Scrt1.o','aarch64-linux-gnu/crti.o','aarch64-linux-gnu/crtn.o',
                         'gcc/aarch64-linux-gnu/12/crtbeginS.o','gcc/aarch64-linux-gnu/12/crtendS.o','ld-linux-aarch64.so.1']:
                item=f.paths['sdk']/'usr/lib'/name;item.parent.mkdir(parents=True,exist_ok=True);item.write_bytes(b'input')
            (f.paths['sdk']/'usr/lib/libc.a').unlink()
            (f.paths['sdk']/'usr/lib/libc.so').write_bytes(b'GROUP ( /usr/lib/libc.so.6 AS_NEEDED ( /usr/lib/loader ) )')
            original=f.probes._execute
            def expand(argv, environment, timeout, maximum):
                if '--help' in argv: return original(argv,environment,timeout,maximum)
                raw=fixture['compile' if '-c' in argv else 'link']
                for name,value in {**{name:str(value) for name,value in f.paths.items()},**f.slots}.items():
                    raw=raw.replace('{{'+name+'}}',value)
                return Result(argv,environment,'/',0,None,1,b'',raw.encode())
            f.probes._execute=expand
            capture=f.driver.capture()
            searches=[a['prefixed_directory']['path'] for a in capture.settings['driver_commands'][1]['commands'][0]['arguments'] if 'prefixed_directory' in a]
            self.assertEqual(searches,['usr/lib/gcc/aarch64-linux-gnu/12','usr/lib/aarch64-linux-gnu','usr/lib/aarch64-linux-gnu','usr/lib','usr/lib'])
            self.assertEqual(f.roots['sdk'].aliases['lib']['target'],'usr/lib')
            self.assertIn({'inventory':f.roots['sdk'],'path':'usr/lib/libc.so'},capture.link_seeds)
            capture.canonical_settings(f.records())

if __name__ == '__main__': unittest.main()
