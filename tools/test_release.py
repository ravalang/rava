"""Release archive identity, extraction, checksums and editor lifecycle."""
import io
import copy
import json
import os
import shutil
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import release as r
from release_editor import prepare
from benchmark import clean_env, run_process, sha
import sys


class ReleaseTests(unittest.TestCase):
    def test_release_environment_preserves_selected_sdk_and_absence(self):
        for sdk in [None, '', '/selected SDK/root']:
            inherited = {'RAVA_CLANG': '/selected toolchain/clang',
                         'CARGO_BUILD_JOBS': '1', 'RUSTUP_TOOLCHAIN': '1.96.0'}
            if sdk is not None:
                inherited['SDKROOT'] = sdk
            with self.subTest(sdk=sdk), patch.dict(os.environ, inherited, clear=True):
                environment = r.release_environment()
            self.assertEqual(environment.get('SDKROOT'), sdk)
            self.assertEqual('SDKROOT' in environment, sdk is not None)
            self.assertEqual(environment['RAVA_CLANG'], inherited['RAVA_CLANG'])
            self.assertEqual(environment['CARGO_BUILD_JOBS'], '1')
            self.assertEqual(environment['RUSTUP_TOOLCHAIN'], '1.96.0')
            self.assertEqual(environment['CARGO_NET_OFFLINE'], 'true')

    def test_release_build_retains_serial_resource_and_toolchain_selection(self):
        with patch.dict(os.environ, {'CARGO_BUILD_JOBS': '1', 'RUSTUP_TOOLCHAIN': '1.96.0'}):
            environment = r.release_environment()
        self.assertEqual(environment['CARGO_BUILD_JOBS'], '1')
        self.assertEqual(environment['RUSTUP_TOOLCHAIN'], '1.96.0')
        with patch.dict(os.environ, {}, clear=True):
            self.assertEqual(r.release_environment()['CARGO_BUILD_JOBS'], '4')
        for jobs in ['', '0', '-1', 'two', '1.5']:
            with patch.dict(os.environ, {'CARGO_BUILD_JOBS': jobs}), self.assertRaisesRegex(ValueError, 'positive integer'):
                r.release_environment()

    def test_release_builds_remap_host_paths_to_neutral_prefixes(self):
        environment = r.remap_paths({'PATH': '/bin'}, '/home/u/src', '/home/u/target', '/home/u/.cargo',
                                    '/home/u/.rustup/toolchains/1.96.0')
        flags = environment['CARGO_ENCODED_RUSTFLAGS'].split('\x1f')
        self.assertEqual(flags, ['--remap-path-prefix=/home/u/src=/rava/src',
                                 '--remap-path-prefix=/home/u/target=/rava/target',
                                 '--remap-path-prefix=/home/u/.cargo/registry=/cargo/registry',
                                 '--remap-path-prefix=/home/u/.rustup/toolchains/1.96.0=/rust/toolchain'])
        self.assertEqual(environment['CFLAGS'], environment['CXXFLAGS'])
        self.assertIn('-ffile-prefix-map=/home/u/src=/rava/src', environment['CFLAGS'])
        self.assertEqual(environment['PATH'], '/bin')
        with self.assertRaisesRegex(ValueError, 'cannot remap'):
            r.remap_paths({}, '/home/u/my src', '/t', '/c', '/s')

    def test_shipping_versions_come_from_cargo_and_must_agree(self):
        packages = [{'name': name, 'version': '9.8.7', 'source': None}
                    for name in ('rava-cli', 'rava-lsp', 'rava-runtime', 'rava-stdlib')]
        self.assertEqual(r.release_version({'packages': packages}), '9.8.7')
        packages[-1]['version'] = '1.2.3'
        with self.assertRaises(ValueError):
            r.release_version({'packages': packages})
        with self.assertRaises(ValueError):
            r.release_version({'packages': packages[:1]})

    def stage(self, directory):
        stage = Path(directory) / 'rava-test'; (stage / 'bin').mkdir(parents=True)
        (stage / 'bin/rava').write_text('binary bytes'); (stage / 'bin/rava').chmod(0o755)
        (stage / 'README.md').write_text('installation')
        (stage / 'SHA256SUMS').write_text(''.join(sha(p) + '  ' + p.relative_to(stage).as_posix() + '\n' for p in sorted(stage.rglob('*')) if p.is_file()))
        return stage

    def test_identical_payload_produces_identical_archive_and_verified_extraction(self):
        with tempfile.TemporaryDirectory(prefix='rava release ') as directory:
            root=Path(directory); stage=self.stage(root)
            first,second=root/'one.tar.gz',root/'two.tar.gz'
            r.archive(stage,first,12345);r.archive(stage,second,12345)
            self.assertEqual(first.read_bytes(),second.read_bytes())
            extracted=r.extract(first,root/'fresh extraction')
            self.assertEqual(r.verify_checksums(extracted),2)
            self.assertTrue((extracted/'bin/rava').stat().st_mode & 0o111)
            with self.assertRaises(FileExistsError): r.archive(stage,first,12345)
            with self.assertRaises(FileExistsError): r.extract(first,root/'fresh extraction')

    def test_tampering_extra_file_and_invalid_checksum_path_fail(self):
        with tempfile.TemporaryDirectory() as directory:
            stage=self.stage(directory)
            (stage/'bin/rava').write_text('changed')
            with self.assertRaises(ValueError): r.verify_checksums(stage)
            (stage/'bin/rava').write_text('binary bytes'); (stage/'extra').write_text('unlisted')
            with self.assertRaises(ValueError): r.verify_checksums(stage)
            (stage/'SHA256SUMS').write_text('0'*64+'  ../outside\n')
            with self.assertRaises(ValueError): r.verify_checksums(stage)

    def test_archive_rejects_traversal_links_special_files_duplicates_and_size(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory)
            for index,(name,kind,duplicate) in enumerate([('../escape',tarfile.REGTYPE,False),('/absolute',tarfile.REGTYPE,False),('rava/link',tarfile.SYMTYPE,False),('rava/device',tarfile.CHRTYPE,False),('rava/file',tarfile.REGTYPE,True)]):
                bundle=root/str(index)
                with tarfile.open(bundle,'w:gz') as stream:
                    info=tarfile.TarInfo(name);info.type=kind;info.linkname='/outside';info.size=1 if kind==tarfile.REGTYPE else 0
                    stream.addfile(info,io.BytesIO(b'x'))
                    if duplicate: stream.addfile(info,io.BytesIO(b'x'))
                with self.assertRaises(ValueError): r.extract(bundle,root/('out'+str(index)))
            stage=self.stage(root);bundle=root/'large';r.archive(stage,bundle,0)
            with patch.object(r,'EXPANSION_LIMIT',1), self.assertRaises(ValueError): r.extract(bundle,root/'limited')
            with tarfile.open(root/'empty','w:gz'): pass
            with self.assertRaises(ValueError): r.extract(root/'empty',root/'empty-out')

    def test_the_installed_adapter_sdk_must_match_release_json(self):
        with tempfile.TemporaryDirectory() as folder:
            installed = Path(folder)
            sdk = installed / 'share/rava/sdk'
            (sdk / 'vendor').mkdir(parents=True)
            (sdk / 'Cargo.toml').write_text('[workspace]\n')
            (sdk / 'vendor/index.json').write_text('{}\n')
            digest = r.sdk_inventory.digest(r.sdk_inventory.record(sdk, 'aarch64-apple-darwin'))
            (installed / 'release.json').write_text(json.dumps(
                {'target': 'aarch64-apple-darwin',
                 'native_sdk': {'path': 'share/rava/sdk', 'inventory': digest}}))
            self.assertEqual(r.verify_native_sdk(installed)['inventory'], digest)
            (sdk / 'Cargo.toml').write_text('[workspace]\nmembers = []\n')
            with self.assertRaises(ValueError): r.verify_native_sdk(installed)
            (sdk / 'Cargo.toml').write_text('[workspace]\n')
            (sdk / 'extra.rs').write_text('')
            with self.assertRaises(ValueError): r.verify_native_sdk(installed)

    def test_failed_setup_is_retained_and_existing_destination_preserved(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);out=root/'out'
            args=['--workspace',str(root),'--output',str(out),'--native-optimization=-O0']
            with patch.object(r, 'run_process') as execute:
                self.assertEqual(r.main(args),1)
                execute.assert_not_called()
            raw=(out/'report.json').read_bytes()
            self.assertEqual(json.loads(raw)['status'],'failed')
            with self.assertRaises(FileExistsError):r.main(args)
            self.assertEqual((out/'report.json').read_bytes(),raw)

    def test_protocol_framing_and_bounded_process_input(self):
        messages=[{'jsonrpc':'2.0','id':1,'result':'é😀'}, {'id':2,'result':None}]
        data=r.frames(messages)
        self.assertEqual(r.read_frames(data),messages)
        with self.assertRaises(ValueError):r.read_frames(data[:-1])
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);source=root/'input';source.write_bytes(data)
            record,stdout,stderr=run_process([sys.executable,'-c','import sys; sys.stdout.buffer.write(sys.stdin.buffer.read())'],root,clean_env(),root/'logs',stdin_path=source)
            self.assertEqual(stdout,data);self.assertEqual(stderr,b'');self.assertEqual(record['status'],'passed')

    def test_editor_preparation_is_local_and_preserves_existing_paths(self):
        with tempfile.TemporaryDirectory(prefix='rava editor ') as directory:
            root=Path(directory);grammar=root/'tree-sitter-rava';grammar.mkdir();(grammar/'grammar.js').write_text('source')
            extension=root/'zed-rava';extension.mkdir()
            (extension/'extension.template.toml').write_text('repository="@@EXTENSION_REPOSITORY@@"\ngrammar="@@GRAMMAR_REPOSITORY@@"\nrev="@@GRAMMAR_REV@@"\n')
            prepare(root)
            before=(extension/'extension.toml').read_bytes()
            self.assertNotIn(b'@@',before);self.assertIn((root/'grammar-local').resolve().as_uri().encode(),before)
            with self.assertRaises(ValueError):prepare(root)
            self.assertEqual((extension/'extension.toml').read_bytes(),before)

    def test_runtime_mismatch_changes_only_the_bridge_symbol_and_requires_identity(self):
        digest = 'a' * 64
        symbol = ('rava_standard_bridge_' + digest).encode()
        archive = b'!<arch>\nheader' + symbol + b'contents' + symbol + b'footer'
        changed = r.mismatched_runtime(archive, digest)
        self.assertEqual(len(changed), len(archive))
        self.assertNotIn(symbol, changed)
        self.assertEqual(changed.replace(b'rava_standard_bridge_' + b'0' * 64, symbol), archive)
        with self.assertRaisesRegex(ValueError, 'symbol missing'):
            r.mismatched_runtime(b'wrong archive', digest)
        with self.assertRaisesRegex(ValueError, 'invalid runtime'):
            r.mismatched_runtime(archive, 'A' * 64)

    def public_lsp_results(self):
        import check_stdlib as c
        table = json.loads((c.ROOT / 'stdlib/bridge-signatures.json').read_text())
        operations = {row['name'] for module in table['modules'] if module['module'] == 'Rava.String'
                      for row in module['operations']}
        return operations, {
            8: {'items': [{'label': name} for name in sorted(operations)], 'isIncomplete': False},
            9: {'contents': {'kind': 'plaintext', 'value': 'Rava.String.grapheme count\n(of: String)\n→ Nat'}},
            10: {'signatures': [{'label': 'Strings.grapheme count\n(of: String)\n→ Nat',
                                 'parameters': [{'label': 'of: String'}]}],
                 'activeSignature': 0, 'activeParameter': 0}}

    def literal_e02_editor_results(self, standard):
        """Installed declarations retained independently of the checker tables."""
        declarations = (
            (10, 'Rava.Arguments',
             ('arguments', 'argument bytes', 'argument strings', 'render issue'),
             'Rava.Arguments.argument strings\n(from: Arguments)\n'
             '→ Outcome of (List of String) because Rava.Arguments.ArgumentIssue\n\nDocumentation',
             'Args.argument strings\n(from: Arguments)\n'
             '→ Outcome of (List of String) because ArgumentIssue',
             'from: Arguments'),
            (14, 'Rava.Codec',
             ('decode value', 'encode value', 'compose codecs', 'constrain codec',
              'validate representation', 'record fields', 'required field', 'decode string',
              'decode boolean', 'decode number', 'decode integer', 'decode natural',
              'at codec field', 'at codec element', 'check tree limits'),
             'Rava.Codec.decode integer\n(from: DataNode)\n'
             '→ Outcome of Int because (Rava.Failure.Failure of '
             '(Rava.Codec.FieldIssue, Rava.Codec.CodecContext))\n\nDocumentation',
             'Codecs.decode integer\n(from: DataNode)\n'
             '→ Outcome of Int because FieldFailure',
             'from: DataNode'),
            (18, 'Rava.Json', ('json tree', 'make json', 'node at', 'string at', 'number at',
                               'integer at', 'boolean at'),
             'Rava.Json.json tree\n(from: Json)\n→ DataTree\n\nDocumentation',
             'Jsons.json tree\n(from: Json)\n→ DataTree', 'from: Json'),
        )
        results = {1: {'capabilities': {'hoverProvider': True}}, 99: None}
        for identifier, module, operations, hover, signature, parameter in declarations:
            results.update({
                identifier: {'items': [{'label': name} for name in operations]},
                identifier + 1: {'contents': {'kind': 'plaintext', 'value': hover}},
                identifier + 2: {'uri': (standard / (module.replace('.', '/') + '.rava')).resolve().as_uri()},
                identifier + 3: {'signatures': [{'label': signature, 'parameters': [{'label': parameter}]}],
                                 'activeSignature': 0, 'activeParameter': 0}})
        results[30] = {'uri': (standard / 'Rava/Failure.rava').resolve().as_uri()}
        results[31] = {'contents': {'value': 'type Rava.Failure.Failure'}}
        return [{'id': key, 'result': value} for key, value in results.items()]

    def test_e02_editor_accepts_literal_canonical_results(self):
        standard = Path('/tmp/installed stdlib')
        responses = self.literal_e02_editor_results(standard)
        result = r.check_e02_lsp_features(responses, standard)
        self.assertEqual(result['status'], 'passed')
        self.assertEqual([row['completion_operations'] for row in result['modules']], [4, 15, 7])
        signatures = {row['id']: row['result'] for row in responses if row['id'] in (13, 17, 21)}
        self.assertEqual([row['signature'] for row in result['modules']],
                         [signatures[identifier]['signatures'][0] for identifier in (13, 17, 21)])
        self.assertTrue(result['failure_definition'])

    def test_e02_editor_refuses_literal_stale_and_wrong_results(self):
        standard = Path('/tmp/installed stdlib')
        responses = self.literal_e02_editor_results(standard)
        cases = (
            (13, 'Args.argument strings\n(from: Arguments)\n'
                 '→ Outcome of (List of String) because Rava.Arguments.ArgumentIssue'),
            (13, 'Args.argument strings\n(from: Arguments)\n'
                 '→ Outcome of (List of String) because Other.Arguments.ArgumentIssue'),
            (13, 'Args.argument strings\n(from: Arguments)\n'
                 '→ Outcome of (List of Nat) because Rava.Arguments.ArgumentIssue'),
            (17, 'Codecs.decode integer\n(from: DataNode)\n'
                 '→ Outcome of Int because (Rava.Failure.Failure of '
                 '(Rava.Codec.FieldIssue, Rava.Codec.CodecContext))'),
            (17, 'Codecs.decode integer\n(from: DataNode)\n'
                 '→ Outcome of Int because (Failure of (FieldIssue, CodecContext))'),
            (17, 'Codecs.decode integer\n(from: DataNode)\n'
                 '→ Outcome of Int because (Rava.Failure.Failure of '
                 '(Rava.Codec.FieldIssue, Rava.Codec.OtherContext))'),
            (17, 'Codecs.decode integer\n(from: DataNode)\n'
                 '→ Outcome of Nat because (Rava.Failure.Failure of '
                 '(Rava.Codec.FieldIssue, Rava.Codec.CodecContext))'),
            (21, 'Jsons.json tree\n(from: Json)\n→ String'),
        )
        for identifier, label in cases:
            with self.subTest(identifier=identifier, label=label):
                changed = copy.deepcopy(responses)
                signature = next(row['result'] for row in changed if row['id'] == identifier)
                signature['signatures'][0]['label'] = label
                with self.assertRaisesRegex(ValueError, 'installed E02 LSP public declaration differs'):
                    r.check_e02_lsp_features(changed, standard)

    def test_e02_editor_refuses_literal_parameter_and_hover_changes(self):
        standard = Path('/tmp/installed stdlib')
        responses = self.literal_e02_editor_results(standard)
        for identifier in (13, 17, 21):
            with self.subTest(identifier=identifier):
                changed = copy.deepcopy(responses)
                signature = next(row['result'] for row in changed if row['id'] == identifier)
                signature['signatures'][0]['parameters'] = [{'label': 'from: Nat'}]
                with self.assertRaisesRegex(ValueError, 'installed E02 LSP public declaration differs'):
                    r.check_e02_lsp_features(changed, standard)
        for identifier, value in (
            (11, 'Rava.Arguments.argument strings\n(from: Arguments)\n'
                 '→ Outcome of (List of String) because ArgumentIssue\n\nDocumentation'),
            (15, 'Rava.Codec.decode integer\n(from: DataNode)\n'
                 '→ Outcome of Int because FieldFailure\n\nDocumentation'),
            (19, 'Rava.Json.json tree\n(from: Json)\n→ String\n\nDocumentation'),
        ):
            with self.subTest(identifier=identifier):
                changed = copy.deepcopy(responses)
                hover = next(row['result'] for row in changed if row['id'] == identifier)
                hover['contents']['value'] = value
                with self.assertRaisesRegex(ValueError, 'installed E02 LSP public declaration differs'):
                    r.check_e02_lsp_features(changed, standard)

    def e02_editor_results(self, standard):
        results = {1: {'capabilities': {'hoverProvider': True}}, 99: None}
        for index, (module, alias, operation, _, _) in enumerate(r.E02_EDITOR_CALLS):
            parameter, result, hover_result = r.E02_EDITOR_TYPES[module]
            results.update({
                10 + index * 4: {'items': [{'label': name} for name in r.E02_OPERATIONS[module]]},
                11 + index * 4: {'contents': {'kind': 'plaintext', 'value': f'{module}.{operation}\n(from: {parameter})\n→ {hover_result}\n\nDocumentation'}},
                12 + index * 4: {'uri': (standard / (module.replace('.', '/') + '.rava')).resolve().as_uri()},
                13 + index * 4: {'signatures': [{'label': f'{alias}.{operation}\n(from: {parameter})\n→ {result}',
                                               'parameters': [{'label': 'from: ' + parameter}]}],
                                'activeSignature': 0, 'activeParameter': 0}})
        results[30] = {'uri': (standard / 'Rava/Failure.rava').resolve().as_uri()}
        results[31] = {'contents': {'value': 'type Rava.Failure.Failure'}}
        return [{'id': key, 'result': value} for key, value in results.items()]

    def test_e02_editor_requires_all_modules_and_public_source_identity(self):
        standard = Path('/tmp/installed stdlib')
        responses = self.e02_editor_results(standard)
        result = r.check_e02_lsp_features(responses, standard)
        self.assertEqual([row['completion_operations'] for row in result['modules']], [4, 15, 7])
        self.assertTrue(result['failure_definition'])
        mutations = [lambda rows: rows.pop(),
                     lambda rows: rows[2]['result']['items'].pop(),
                     lambda rows: rows[3]['result']['contents'].update(value='_rava_hidden'),
                     lambda rows: rows[4]['result'].update(uri='file:///wrong.rava'),
                     lambda rows: rows[5]['result'].update(activeParameter=1),
                     lambda rows: rows.append({'id': 99, 'error': {'code': -1}}),
                     lambda rows: rows.append({'method': 'textDocument/publishDiagnostics',
                                              'params': {'diagnostics': [{'message': 'broken'}]}})]
        for mutate in mutations:
            changed = copy.deepcopy(responses)
            mutate(changed)
            with self.assertRaisesRegex(ValueError, 'installed E02 LSP'):
                r.check_e02_lsp_features(changed, standard)

    def test_installed_lsp_requires_every_public_completion_and_exact_signature(self):
        operations, results = self.public_lsp_results()
        self.assertEqual(r.check_standard_lsp_features(results, operations), {
            'completion_operations': len(operations), 'public_hover': True, 'public_signature': True,
            'private_intrinsics_hidden': True})
        mutations = [lambda v: v.pop(8), lambda v: v[8]['items'].pop(),
                     lambda v: v[9]['contents'].update(value='Rava.String.grapheme count of String'),
                     lambda v: v[9]['contents'].update(value='Rava.String.scalar count of Nat'),
                     lambda v: v[10]['signatures'][0].update(label='Strings.grapheme count\n(of: Nat)\n→ Nat'),
                     lambda v: v[10]['signatures'][0].update(label='Strings.grapheme count\n(of: String)\n→ String'),
                     lambda v: v[10]['signatures'][0].update(parameters=[{'label': 'from: String'}])]
        for mutation in mutations:
            changed = copy.deepcopy(results)
            mutation(changed)
            with self.assertRaisesRegex(ValueError, 'installed LSP standard-library'):
                r.check_standard_lsp_features(changed, operations)
        for identifier in (8, 9, 10):
            changed = copy.deepcopy(results)
            changed[identifier]['documentation'] = '_rava_string_grapheme_count'
            with self.assertRaisesRegex(ValueError, 'private standard intrinsic'):
                r.check_standard_lsp_features(changed, operations)

    def test_native_settlement_restores_library_and_retains_failed_executable(self):
        for fail in (False, True):
            with self.subTest(fail=fail), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                library = root / 'stdlib'; library.mkdir()
                (library / 'module.rava').write_bytes(b'original library bytes')
                binary = root / 'program'; binary.write_bytes(b'native program')
                relocated = root / 'relocated'
                def call(command, *, expected):
                    self.assertFalse(library.exists())
                    self.assertFalse(binary.exists())
                    self.assertEqual(command, [relocated])
                    self.assertEqual(relocated.read_bytes(), b'native program')
                    self.assertEqual(expected, b'true\n')
                    if fail:
                        raise RuntimeError('execution failed')
                if fail:
                    with self.assertRaisesRegex(RuntimeError, 'execution failed'):
                        r.settle_standard_native(binary, b'true\n', library, relocated, call)
                else:
                    r.settle_standard_native(binary, b'true\n', library, relocated, call)
                self.assertEqual((library / 'module.rava').read_bytes(), b'original library bytes')
                self.assertEqual(relocated.exists(), fail)

    def test_extracted_qualification_uses_shipped_cases_locks_and_restores_runtime(self):
        import check_stdlib as c
        with tempfile.TemporaryDirectory(prefix='rava release harness ') as directory:
            root = Path(directory)
            stage = root / 'rava-test'
            (stage / 'bin').mkdir(parents=True)
            for name in ['rava', 'rava-lsp']:
                (stage / 'bin' / name).write_bytes(b'fixture tool')
            bridge = 'a' * 64
            runtime_bytes = b'archive:rava_standard_bridge_' + bridge.encode()
            (stage / 'bin/librava_runtime.a').write_bytes(runtime_bytes)
            standard = stage / 'share/rava/stdlib'
            (standard / 'Rava').mkdir(parents=True)
            (standard / 'Rava/String.rava').write_text('domain Rava.String\n')
            (standard / 'catalog.json').write_text(json.dumps({'unicode_profile': '16.0.0', 'bridge_digest': bridge}))
            (standard / 'bridge-signatures.json').write_bytes((c.ROOT / 'stdlib/bridge-signatures.json').read_bytes())
            matrix = stage / 'share/rava/qualification/standard-string.json'
            matrix.parent.mkdir(parents=True)
            matrix.write_bytes((c.ROOT / 'crates/rava-compiler/tests/fixtures/standard-string.json').read_bytes())
            shutil.copytree(c.ROOT / 'examples/complete/e02', stage / 'share/rava/qualification/e02')
            count = len(c.operation_matrix(c.ROOT))
            operations = len({row['operation'] for row in c.operation_matrix(c.ROOT)})
            sdk = stage / 'share/rava/sdk'
            (sdk / 'crates/rava-adapter-sdk/src').mkdir(parents=True)
            (sdk / 'crates/rava-adapter-sdk/src/lib.rs').write_text('// SDK fixture\n')
            (sdk / 'Cargo.toml').write_text('[workspace]\n')
            sdk_digest = r.sdk_inventory.digest(r.sdk_inventory.record(sdk, 'aarch64-apple-darwin'))
            (stage / 'release.json').write_text(json.dumps(
                {'version': '9.8.7', 'target': 'aarch64-apple-darwin',
                 'native_sdk': {'path': 'share/rava/sdk', 'inventory': sdk_digest, 'files': 2, 'bytes': 30}}))
            editor = stage / 'share/rava/editor'
            (editor / 'tree-sitter-rava/src/tree_sitter').mkdir(parents=True)
            (editor / 'tree-sitter-rava/src/tree_sitter/LICENSE').write_text('license')
            (editor / 'zed-rava/languages/rava').mkdir(parents=True)
            for name in ['highlights', 'indents', 'outline', 'injections', 'textobjects', 'runnables']:
                (editor / 'zed-rava/languages/rava' / (name + '.scm')).write_text('query')
            (stage / 'SHA256SUMS').write_text(''.join(sha(p) + '  ' + p.relative_to(stage).as_posix() + '\n'
                                                       for p in sorted(stage.rglob('*')) if p.is_file()))
            bundle = root / 'bundle.tar.gz'
            r.archive(stage, bundle, 0)
            failures = {'standard-package-missing-lock': 'E_LOCK_MISSING',
                        'standard-package-stale-lock': 'E_LOCK_STALE',
                        'standard-format-readonly': 'E_IO', 'standard-wrong-runtime': 'E_TOOLCHAIN'}
            def process(command, cwd, environment, logs, **kwargs):
                self.assertFalse(any(key.startswith(('RAVA_', 'CARGO_')) for key in environment))
                installed = Path(environment['PATH'].split(os.pathsep)[0]).parent
                standard = installed / 'share/rava/stdlib'
                runtime = installed / 'bin/librava_runtime.a'
                label = logs.name
                if label in failures:
                    logs.mkdir(parents=True)
                    detail = 'link native executable: rava_standard_bridge_' + bridge if label == 'standard-wrong-runtime' else 'fixture refusal'
                    if label == 'standard-wrong-runtime': self.assertNotEqual(runtime.read_bytes(), runtime_bytes)
                    failure = {'diagnostics': [{'code': failures[label], 'message': detail}]}
                    (logs / 'stdout.log').write_bytes(b'')
                    (logs / 'stderr.log').write_text(json.dumps(failure))
                    raise r.ProcessFailure({'exit_code': 1, 'status': 'failed', 'error': 'process exited 1'})
                if label == 'version': output = b'rava 9.8.7 M08\n'
                elif label == 'standard-package-lock':
                    data = {'lock_version': 2, 'standard': {'bridge_digest': bridge,
                            'bundle_digest': r.digest((standard / 'catalog.json').read_bytes()), 'selected': ['Rava.String']},
                            'modules': {'Rava.String': {'origin': 'standard'}}}
                    (cwd / 'package/rava.lock').write_text(json.dumps(data))
                    output = b'{}'
                elif label == 'lsp':
                    uri = (standard / 'Rava/String.rava').as_uri()
                    responses = [{'id': 1, 'result': {'capabilities': {'documentHighlightProvider': True}}},
                                 {'id': 2, 'result': ['main']}, {'id': 3, 'result': None},
                                 {'id': 4, 'result': {'uri': uri}}, {'id': 7, 'result': {'uri': uri}},
                                 {'id': 5, 'error': {'code': -32803, 'message': 'read-only'}}, {'id': 6, 'result': []}]
                    _, public = self.public_lsp_results()
                    responses.extend({'id': identifier, 'result': value} for identifier, value in public.items())
                    requests = r.read_frames(Path(kwargs['stdin_path']).read_bytes())
                    request_by_id = {request['id']: request for request in requests if 'id' in request}
                    for identifier, method, character in [(8, 'completion', 22), (9, 'hover', 14), (10, 'signatureHelp', 41)]:
                        request = request_by_id[identifier]
                        self.assertEqual(request['method'], 'textDocument/' + method)
                        self.assertEqual(request['params']['position'], {'line': 3, 'character': character})
                        self.assertEqual(request['params']['textDocument']['uri'], (cwd / 'language-server.rava').as_uri())
                    self.assertTrue(any(row.get('method') == 'textDocument/didChange' for row in requests))
                    output = r.frames(responses)
                elif label == 'e02-lsp':
                    requests = r.read_frames(Path(kwargs['stdin_path']).read_bytes())
                    self.assertEqual(len([row for row in requests if row.get('method') == 'textDocument/completion']), 3)
                    output = r.frames(self.e02_editor_results(standard))
                elif label.startswith('e02-native-without-sources-'):
                    self.assertFalse(standard.exists())
                    self.assertFalse(list((cwd / 'e02').rglob('*.rava')))
                    self.assertFalse((installed / 'share/rava/qualification/e02').exists())
                    self.assertTrue(all(not isinstance(arg, bytes) for arg in command))
                    output = b'50\n' if label.endswith('-0') else b'-1\n'
                elif label == 'editor-prepare':
                    editor = installed / 'share/rava/editor'
                    (editor / 'zed-rava/extension.toml').write_text((editor / 'grammar-local').as_uri())
                    output = b''
                elif len(command) > 1 and command[1] == 'build':
                    self.assertEqual(runtime.read_bytes(), runtime_bytes)
                    output_path = Path(command[command.index('-o') + 1])
                    if output_path.name.startswith('string-case-'):
                        self.assertFalse([path for path in cwd.glob('string-case-*')
                                          if path.suffix != '.rava'], 'previous native case still retained')
                    output_path.write_text('executable')
                    output = b'{"native_optimization":"-O0"}'
                elif label.startswith('standard-native-without-sources-'):
                    self.assertFalse(standard.exists())
                    self.assertFalse((cwd / 'package').exists())
                    self.assertFalse(list(cwd.glob('*.rava')))
                    output = b'true\n' if int(label.rsplit('-', 1)[1]) < count else b'1\n'
                elif label.startswith('standard-case-'): output = b'true\n'
                elif label == 'standard-package-locked-reference': output = b'1\n'
                else: output = b'{"success":true}'
                return {'status': 'passed', 'exit_code': 0}, output, b''
            environment = {'PATH': os.environ['PATH'], 'RAVA_STANDARD_LIBRARY': '/checkout/override',
                           'RAVA_RUNTIME_LIB': '/checkout/runtime', 'RAVA_CLANG': '/checkout/clang', 'CARGO_HOME': '/checkout/cargo'}
            def e02(compiler, runtime, standard_root, fixtures, work, call, *, identity):
                self.assertEqual(fixtures, standard_root.parent / 'qualification/e02')
                shutil.copytree(fixtures, work / 'e02-application')
                starter, application = work / 'starter', work / 'application'
                starter.write_bytes(b'starter binary'); application.write_bytes(b'application binary')
                return {'identity': identity}, [(starter, (), b'50\n'),
                                               (application, (b'--', b'\xff'), b'-1\n'),
                                               (application, (b'--', b'\xfe'), b'-1\n')]
            with patch.object(r, 'CORPUS', []), patch.object(r, 'run_process', side_effect=process), \
                    patch.object(r, 'verify_e02', side_effect=e02), \
                    patch('qualify_stdlib.release_e02_process_logs', create=True, return_value={'retained': True}):
                result = r.qualify(bundle, root / 'logs', environment, '-O0')
            self.assertEqual(result['standard_library']['operation_cases'], count)
            self.assertEqual(result['standard_library']['operations'], operations)
            self.assertEqual(result['standard_library']['package_lock_schema'], 2)
            self.assertTrue(result['standard_library']['mismatched_runtime_rejected'])
            self.assertEqual(result['standard_library']['editor_features']['completion_operations'], operations)
            self.assertTrue(result['standard_library']['editor_features']['private_intrinsics_hidden'])
            labels = [row['label'] for row in result['commands']]
            self.assertEqual(len([label for label in labels if label.startswith('standard-case-')]), 3 * count)
            self.assertEqual(len([label for label in labels if label.startswith('standard-native-without-sources-')]), count + 2)
            self.assertEqual(result['e02']['source_removed_native']['cases'], 3)
            self.assertEqual(result['e02']['source_removed_native']['results'][1]['arguments_hex'], ['2d2d', 'ff'])
            self.assertEqual(result['e02_editor']['status'], 'passed')
            self.assertEqual(result['e02_process_logs'], {'retained': True})

    def test_patched_dependencies_keep_notices_and_portable_source_identity(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            dependency = root / 'third-party' / 'image-webp'
            dependency.mkdir(parents=True)
            (dependency / 'LICENSE-MIT').write_text('upstream license')
            (dependency / 'PROVENANCE.md').write_text('pinned upstream and changes')
            rust = root / 'rust' / 'share' / 'doc' / 'rust'
            (rust / 'licenses').mkdir(parents=True)
            for path in [rust / 'COPYRIGHT.html', rust / 'COPYRIGHT-library.html', rust / 'licenses' / 'MIT.txt']:
                path.write_text('Rust license')
            suffix = root / 'stdlib/http'
            suffix.mkdir(parents=True)
            (suffix / 'public_suffix_list.dat').write_text('com\norg\n')
            (suffix / 'LICENSE').write_text('MPL-2.0 license fixture')
            (suffix / 'inputs.json').write_text(json.dumps({
                'sha256': sha(suffix / 'public_suffix_list.dat'),
                'version': 'fixture', 'license': 'MPL-2.0',
                'source': 'https://publicsuffix.org/list/public_suffix_list.dat'}))
            metadata = {'packages': [
                {'id': 'root', 'name': 'rava-cli', 'source': None, 'manifest_path': str(root / 'Cargo.toml')},
                {'id': 'codec', 'name': 'image-webp', 'version': '0.2.4', 'source': None,
                 'manifest_path': str(dependency / 'Cargo.toml'), 'license': 'MIT OR Apache-2.0',
                 'license_file': None, 'repository': 'https://github.com/image-rs/image-webp'}],
                'resolve': {'nodes': [
                    {'id': 'root', 'deps': [{'pkg': 'codec', 'dep_kinds': [{'kind': None}]}]},
                    {'id': 'codec', 'deps': []}]}}
            stage = root / 'stage'
            self.assertEqual(r.notices(root, stage, metadata, root / 'rust'), 2)
            rows = json.loads((stage / 'share/rava/notices/dependencies.json').read_text())
            self.assertEqual(rows[0]['source'], 'path+third-party/image-webp')
            self.assertEqual({Path(f['path']).name for f in rows[0]['files']}, {'LICENSE-MIT', 'PROVENANCE.md'})
            self.assertNotIn(str(root), json.dumps(rows))
            for entry in rows[0]['files']:
                self.assertEqual(sha(stage / entry['path']), entry['sha256'])
            self.assertEqual(rows[1]['name'], 'public-suffix-list')
            self.assertEqual({Path(f['path']).name for f in rows[1]['files']},
                             {'LICENSE', 'inputs.json', 'public_suffix_list.dat'})
            for entry in rows[1]['files']:
                self.assertEqual(sha(stage / entry['path']), entry['sha256'])
            (suffix / 'public_suffix_list.dat').write_text('changed\n')
            with self.assertRaisesRegex(ValueError, 'pinned identity'):
                r.notices(root, root / 'wrong-suffix', metadata, root / 'rust')
            (dependency / 'LICENSE-MIT').unlink()
            with self.assertRaisesRegex(ValueError, 'missing dependency notices'):
                r.notices(root, root / 'missing-license', metadata, root / 'rust')

    def test_missing_license_text_fails_packaging(self):
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);package=root/'dependency';package.mkdir()
            metadata={'packages':[{'id':'root','name':'rava-cli','source':None,'manifest_path':str(root/'Cargo.toml')},{'id':'dep','name':'unknown','version':'1','source':'registry','license':'MIT','license_file':None,'manifest_path':str(package/'Cargo.toml')}],
                      'resolve':{'nodes':[{'id':'root','deps':[{'pkg':'dep','dep_kinds':[{'kind':None}]}]},{'id':'dep','deps':[]}]}}
            with self.assertRaisesRegex(ValueError,'missing dependency notices'):
                r.notices(root,root/'stage',metadata,root/'rust')


if __name__=='__main__':unittest.main()
