#!/usr/bin/env python3
"""Run the repository gate in stages, reusing every stage whose exact inputs already passed.

Design 107. A stage's key covers its program, its key environment and every tracked file it may
read; a stored passed result for that key is reused, never recomputed. Rust test executables are
keyed by `tools/gate_runner.py`, which Cargo invokes as its test runner.
"""
from __future__ import annotations

import argparse
import ast
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import threading

SCHEMA = 'rava.gate-stage-result'
SUMMARY_SCHEMA = 'rava.gate-run'
ROOT = Path(__file__).resolve().parents[1]
STORE_VARIABLE = 'RAVA_GATE_STORE'
DEFAULT_STORE = Path.home() / 'Dev' / 'rava-gate-store'
KEY_VARIABLES = ('SDKROOT', 'RAVA_CLANG', 'RUSTUP_TOOLCHAIN', 'CARGO_INCREMENTAL',
                 'CARGO_PROFILE_DEV_DEBUG', 'CARGO_PROFILE_TEST_DEBUG', 'CARGO_PROFILE_TEST_STRIP')
PRODUCT = ('rava', 'rava-lsp', 'rava-stdlib-payload', 'librava_runtime.a')
WORKERS = 6
PRODUCT_WORKERS = 2
COMPLETED = 'Rust, Python, specification, and native source verification completed.'
PYTHON_ROOTS = ('tools/', 'docs/spec/v0.1/tools/')
RUST_EXCLUDED = ('tools/', 'editors/', 'site/', 'examples/', 'fixtures/')
PRODUCT_EXCLUDED = ()
# Every file under docs/ except the specification is a note: no stage reads it unless its
# code names it.
NOTES = 'docs/'
SPECIFICATION = 'docs/spec/'
RUST_LITERAL = re.compile(r'"((?:[^"\\\n]|\\.)*)"')
STAGE_NAME = re.compile(r'[^A-Za-z0-9_.:+-]')


def sha_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha_file(path):
    digest = hashlib.sha256()
    with Path(path).open('rb') as stream:
        while block := stream.read(1 << 20):
            digest.update(block)
    return digest.hexdigest()


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(',', ':'), ensure_ascii=True).encode()


def tracked_files(root):
    """Every tracked file and the SHA-256 of its current bytes."""
    names = subprocess.run(['git', 'ls-files', '-z'], cwd=root, check=True, capture_output=True).stdout
    files = {}
    for name in sorted(n for n in names.decode().split('\0') if n):
        path = root / name
        if path.is_symlink():
            files[name] = sha_bytes(os.readlink(path).encode())
        elif path.is_file():
            files[name] = sha_file(path)
    return files


def digest_files(files, include):
    digest = hashlib.sha256()
    count = 0
    for name, value in files.items():
        if include(name):
            digest.update(f'{name}\0{value}\n'.encode())
            count += 1
    return digest.hexdigest(), count


def normalized(literal):
    text = literal.replace('\\\\', '/').lstrip('/')
    while text.startswith(('./', '../')):
        text = text[3:] if text.startswith('../') else text[2:]
    return text


def named_path(literal, root_prefix):
    """What a literal names inside an excluded root: the whole root, one path, or nothing."""
    text = normalized(literal)
    bare = root_prefix.rstrip('/')
    if text == bare:
        return root_prefix
    if not text.startswith(root_prefix):
        index = text.find('/' + root_prefix)
        if index < 0:
            return None
        text = text[index + 1:]
    remainder = text[len(root_prefix):].strip('/')
    return root_prefix if not remainder or '{' in remainder else root_prefix + remainder


BARE_ROOTS = {'tools', 'editors', 'docs'}
PATH_CONTEXT = re.compile(r'CARGO_MANIFEST_DIR|\broot\b|workspace|\.\./|Path::new|PathBuf::from')
# A standalone module path is a compiler input, already covered by the executable hash.
COMPILED_PATH = re.compile(r'\s*#\[\s*path\s*=\s*"(?:[^"\\]|\\.)*"\s*\]\s*')


def rust_literals(root, files):
    """String literals in Rust code. A bare folder word such as "tools" counts as a path only on a
    line that builds a workspace path; elsewhere it is an enum value, a JSON key or a staging name."""
    literals = set()
    for name in files:
        if name.endswith('.rs') and name.startswith(('crates/', 'xtask/')):
            for line in (root / name).read_text(errors='replace').splitlines():
                if COMPILED_PATH.fullmatch(line):
                    continue
                for match in RUST_LITERAL.finditer(line):
                    if match[1] not in BARE_ROOTS or PATH_CONTEXT.search(line):
                        literals.add(match[1])
    return literals


def python_literals(paths):
    literals = set()
    for path in paths:
        try:
            tree = ast.parse(path.read_bytes())
        except (SyntaxError, ValueError):
            continue
        literals.update(node.value for node in ast.walk(tree)
                        if isinstance(node, ast.Constant) and isinstance(node.value, str))
    return literals


@dataclass
class Narrowing:
    """Exclusions kept or dropped for one stage after the literal guard (decision 11)."""
    roots: tuple = ()
    markdown: bool = True
    sources: bool = False
    kept_files: set = field(default_factory=set)
    kept_roots: list = field(default_factory=list)

    def include(self, name):
        if name in self.kept_files:
            return True
        if name.endswith('.md'):
            if self.markdown and not name.startswith((SPECIFICATION, 'examples/')):
                return False
        elif name.startswith(NOTES) and not name.startswith(SPECIFICATION) and NOTES not in self.kept_roots:
            return False
        if any(name.startswith(prefix) for prefix in self.roots):
            return False
        if self.sources and name.endswith('.rs') and name.startswith(('crates/', 'xtask/')):
            return False
        return True


def narrow(files, literals, roots=(), sources=False, python_closure=None):
    """Apply exclusions, keeping every excluded path the stage's own code names.

    A literal naming a whole excluded root keeps the root; a literal naming a file or folder
    inside it keeps only that file or folder.
    """
    kept_roots, kept_files = [], set()
    for prefix in (NOTES, *roots):
        named = {path for literal in literals if (path := named_path(literal, prefix))}
        if prefix in named:
            kept_roots.append(prefix)
            continue
        for path in named:
            kept_files.update(name for name in files if name == path or name.startswith(path.rstrip('/') + '/'))
    markdown = not any('*.md' in literal for literal in literals)
    for literal in literals:
        tail = normalized(literal)
        if tail and literal.endswith(('.md', '.rs', '.py')):
            kept_files.update(name for name in files if name == tail or name.endswith('/' + tail))
    if python_closure is not None:
        kept_files.update(python_closure)
    return Narrowing(roots=tuple(r for r in roots if r not in kept_roots), markdown=markdown,
                     sources=sources, kept_files=kept_files, kept_roots=kept_roots)


def python_closure(root, entry, files):
    """Tracked Python files an entry script can import or launch, or None when dynamic."""
    search = [entry.parent, root / 'tools']
    seen, stack = set(), [entry]
    while stack:
        path = stack.pop()
        if path in seen or not path.is_file():
            continue
        seen.add(path)
        try:
            tree = ast.parse(path.read_bytes())
        except (SyntaxError, ValueError):
            return None
        for node in ast.walk(tree):
            modules = []
            if isinstance(node, ast.Import):
                modules = [alias.name for alias in node.names]
            elif isinstance(node, ast.ImportFrom):
                if node.level:
                    base = path.parent
                    for _ in range(node.level - 1):
                        base = base.parent
                    stem = (node.module or '').replace('.', '/')
                    for alias in node.names:
                        for candidate in (base / stem / (alias.name + '.py'), base / (stem + '.py'),
                                          base / stem / '__init__.py'):
                            stack.append(candidate)
                    continue
                modules = [node.module] + [f'{node.module}.{alias.name}' for alias in node.names]
            elif isinstance(node, ast.Call) and dynamic_call(node):
                fixed = fixed_module(node)
                if fixed is None:
                    return None
                modules = [fixed]
            elif isinstance(node, ast.Constant) and isinstance(node.value, str) and node.value.endswith('.py'):
                tail = normalized(node.value)
                stack.extend(root / name for name in files if name == tail or name.endswith('/' + tail))
            for module in modules:
                parts = module.split('.')
                for directory in search:
                    for index in range(1, len(parts) + 1):
                        stem = directory.joinpath(*parts[:index])
                        stack.extend((stem.with_suffix('.py'), stem / '__init__.py'))
    return {str(path.relative_to(root)) for path in seen if path.is_relative_to(root)}


def dynamic_call(node):
    function = node.func
    name = function.id if isinstance(function, ast.Name) else function.attr if isinstance(function, ast.Attribute) else None
    return name in ('exec', '__import__', 'import_module', 'run_path', 'run_module', 'spec_from_file_location')


def fixed_module(node):
    """The module a dynamic import names with a fixed string, or None when it is computed."""
    function = node.func
    name = function.id if isinstance(function, ast.Name) else function.attr
    if name in ('__import__', 'import_module', 'run_module') and node.args \
            and isinstance(node.args[0], ast.Constant) and isinstance(node.args[0].value, str):
        return node.args[0].value
    return None


def foreign_python(name, closure):
    return name.endswith('.py') and name.startswith(PYTHON_ROOTS) and name not in closure


def tool_identity(command, env):
    # Run-specific locations are not identity: tools may mention them in warnings.
    env = {name: value for name, value in env.items() if name != 'TMPDIR'}
    try:
        result = subprocess.run(command, capture_output=True, text=True, env=env, timeout=60)
        return result.stdout + result.stderr
    except OSError as error:
        return 'unavailable: ' + type(error).__name__


def key_environment(env):
    identity = {name: env.get(name) for name in KEY_VARIABLES}
    identity['rustc'] = tool_identity(['rustc', '-vV'], env)
    # Only the selected toolchain clang: the system stub would offer to install developer tools.
    clang = env.get('RAVA_CLANG')
    identity['clang'] = tool_identity([clang, '--version'], env) if clang else None
    identity['python'] = platform.python_version()
    identity['os'] = tool_identity(['sw_vers'], env) if sys.platform == 'darwin' else platform.platform()
    tree_sitter = env.get('RAVA_TREE_SITTER')
    identity['tree_sitter'] = sha_file(tree_sitter) if tree_sitter and Path(tree_sitter).is_file() else None
    return identity


class Store:
    """Immutable passed results, one directory per stage key (decision 10)."""

    def __init__(self, path):
        self.path = Path(path)

    def entry(self, stage, key):
        return self.path / STAGE_NAME.sub('_', stage) / key

    def lookup(self, stage, key):
        entry = self.entry(stage, key)
        try:
            result = json.loads((entry / 'result.json').read_bytes())
            if (result.get('schema') != SCHEMA or result.get('version') != 1 or result.get('stage') != stage
                    or result.get('key') != key or result.get('status') != 'passed'):
                return None
            for name, record in {'log.txt': result['log'], **result.get('outputs', {})}.items():
                path = entry / ('log.txt' if name == 'log.txt' else 'outputs/' + name)
                if not path.is_file() or sha_file(path) != record['sha256']:
                    return None
            return result
        except (OSError, ValueError, KeyError, TypeError):
            return None

    def save(self, stage, key, result, log, outputs=()):
        final = self.entry(stage, key)
        if self.lookup(stage, key) is not None:
            return final
        final.parent.mkdir(parents=True, exist_ok=True)
        staging = Path(tempfile.mkdtemp(prefix='.saving-', dir=final.parent))
        try:
            (staging / 'log.txt').write_bytes(log)
            recorded = {}
            for relative, source in outputs:
                target = staging / 'outputs' / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(source, target)
                recorded[relative] = {'sha256': sha_file(target), 'bytes': target.stat().st_size}
            result = {**result, 'schema': SCHEMA, 'version': 1, 'stage': stage, 'key': key, 'status': 'passed',
                      'log': {'file': 'log.txt', 'sha256': sha_bytes(log), 'bytes': len(log)},
                      'outputs': recorded}
            (staging / 'result.json').write_bytes(json.dumps(result, indent=2, sort_keys=True).encode() + b'\n')
            try:
                os.rename(staging, final)
            except OSError:
                if self.lookup(stage, key) is None:
                    raise
        finally:
            if staging.exists():
                shutil.rmtree(staging)
        return final


@dataclass
class Stage:
    name: str
    command: list
    mode: str                      # always | keyed
    kind: str = 'python'           # python | product | cargo | always
    script: str | None = None
    report: str | None = None
    key: str | None = None
    status: str = 'pending'
    log: bytes = b''
    source: dict | None = None
    narrowing: list = field(default_factory=list)


def stages(root, python):
    def py(*arguments):
        return [python, '-B', *arguments]
    report = 'target/qualification/'
    product_tool = {'--payload-tool': 'rava-stdlib-payload', '--compiler': 'rava', '--runtime': 'librava_runtime.a'}
    rows = [Stage('python-version', py('-c', "import sys; sys.version_info >= (3, 11) or sys.exit("
                                       "'Rava verification requires Python 3.11 or newer; set PYTHON to that interpreter')"),
                  'always', 'always'),
            Stage('editor', py('tools/verify_zed.py', '--report', report + 'editor.json'), 'always', 'always'),
            Stage('build', ['cargo', 'build', '--workspace', '--frozen'], 'always', 'always'),
            Stage('fmt', ['cargo', 'fmt', '--all', '--', '--check'], 'always', 'always'),
            Stage('clippy', ['cargo', 'clippy', '--workspace', '--all-targets', '--frozen', '--', '-D', 'warnings'],
                  'always', 'always'),
            Stage('rust-test-build', ['cargo', 'test', '--workspace', '--all-targets', '--frozen', '--no-run'],
                  'always', 'always'),
            Stage('rust-test', ['cargo', 'test', '--workspace', '--all-targets', '--frozen', '--no-fail-fast'],
                  'always', 'cargo'),
            Stage('rust-doc', ['cargo', 'test', '--workspace', '--doc', '--frozen'], 'keyed', 'cargo'),
            Stage('launch-capture', ['cargo', 'run', '--offline', '--locked', '-p', 'rava-host', '--example',
                                     'launch_capture', '--', '--self-test'], 'keyed', 'cargo')]
    for module in sorted((root / 'tools').glob('test_*.py')):
        rows.append(Stage('python-unit:' + module.stem, py('-m', 'unittest', 'discover', '-s', 'tools', '-p', module.name),
                          'keyed', 'python', script='tools/' + module.name))
    for name, script in [('registry', 'tools/check_registry.py'),
                         ('diagnostics-check', 'tools/check_diagnostics.py'),
                         ('spec-check', 'docs/spec/v0.1/tools/check_spec.py')]:
        rows.append(Stage(name, py(script), 'keyed', 'python', script=script))
    for name, script, output in [('stdlib', 'tools/check_stdlib.py', 'stdlib.json'),
                                 ('e02', 'tools/check_e02.py', 'e02.json'),
                                 ('http', 'tools/verify_http.py', 'http.json')]:
        command = py(script, '--workspace', '{root}')
        for flag, artifact in product_tool.items():
            command += [flag, '{target}/debug/' + artifact]
        rows.append(Stage(name, command + ['--report', '{root}/' + report + output], 'keyed', 'product',
                          script=script, report=report + output))
    # What would be published is checked on every run (Design 128): in the private source by its
    # publication check over a fresh export, in a published tree by the citation and link check.
    if (root / 'publication/check_private.py').is_file():
        rows.append(Stage('export-check', py('publication/check_private.py', '--fresh-export'), 'keyed', 'python',
                          script='publication/check_private.py'))
    else:
        rows.append(Stage('export-check', py('tools/published_citations.py', '--root', '{root}'), 'keyed',
                          'python', script='tools/published_citations.py'))
    rows.append(Stage('native-probe', [], 'always', 'always'))
    for name, script, extra, output in [
            ('native-smoke', 'tools/native_smoke.py', ['--workspace', '{root}'], 'native-smoke.json'),
            ('properties', 'tools/property_campaign.py', ['--cases', '24'], 'typed-properties.json'),
            ('schedules', 'tools/query_schedules.py', [], 'm08-query-schedules.json'),
            ('package-smoke', 'tools/package_smoke.py', ['--workspace', '{root}'], 'package-smoke.json'),
            ('m05-smoke', 'tools/m05_smoke.py', ['--workspace', '{root}'], 'm05-smoke.json'),
            ('complete-programs', 'tools/complete_programs.py', ['--workspace', '{root}'], 'm07-complete-programs.json')]:
        target = ('{root}/' if '--workspace' in extra else '') + report + output
        rows.append(Stage(name, py(script, *extra, '--report', target), 'keyed', 'product',
                          script=script, report=report + output))
    return rows


def expand(command, root, target):
    return [part.replace('{root}', str(root)).replace('{target}', str(target)) for part in command]


def native_probe(root, env):
    """The xtask C compile/link/run probe."""
    parent = root / 'target' / 'native-smoke'
    parent.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix='gate-probe-', dir=parent))
    lines = []
    try:
        (directory / 'entry.c').write_text('#include <stdio.h>\nextern int rava_link_probe(void);\n'
                                           'int main(void) { printf("%d\\n", rava_link_probe()); return 0; }\n')
        (directory / 'probe.c').write_text('int rava_link_probe(void) { return 6 * 7; }\n')
        cc = env.get('CC', 'cc')
        for command in ([cc, '-std=c11', '-Wall', '-Wextra', '-Werror', '-c', str(directory / 'entry.c'), '-o',
                         str(directory / 'entry.o')],
                        [cc, '-std=c11', '-Wall', '-Wextra', '-Werror', '-c', str(directory / 'probe.c'), '-o',
                         str(directory / 'probe.o')],
                        [cc, str(directory / 'entry.o'), str(directory / 'probe.o'), '-o', str(directory / 'probe-app')]):
            lines.append('+ ' + ' '.join(command))
            result = subprocess.run(command, env=env, capture_output=True)
            lines.append((result.stdout + result.stderr).decode(errors='replace'))
            if result.returncode:
                return 1, '\n'.join(lines).encode()
        result = subprocess.run([str(directory / 'probe-app')], env=env, capture_output=True)
        if result.returncode or result.stdout != b'42\n' or result.stderr:
            lines.append(f'native probe failed: status={result.returncode} stdout={result.stdout!r}')
            return 1, '\n'.join(lines).encode()
        lines.append('Native object compile/link/run passed: 42')
        return 0, ('\n'.join(lines) + '\n').encode()
    finally:
        shutil.rmtree(directory, ignore_errors=True)


def report_outputs(root, report_path):
    """The report and the qualification files it names, as (relative, absolute) pairs."""
    qualification = root / 'target/qualification'
    outputs = [(str(report_path.relative_to(root)), report_path)]
    value = json.loads(report_path.read_bytes())
    named = set()

    def walk(item):
        if isinstance(item, dict):
            for child in item.values():
                walk(child)
        elif isinstance(item, list):
            for child in item:
                walk(child)
        elif isinstance(item, str) and item.startswith(str(qualification) + '/'):
            named.add(Path(item))
    walk(value)
    for path in sorted(named):
        if path.is_file():
            outputs.append((str(path.relative_to(root)), path))
        elif path.is_dir():
            outputs.extend((str(child.relative_to(root)), child) for child in sorted(path.rglob('*'))
                           if child.is_file())
    return outputs


class Gate:
    def __init__(self, root, store, full, env):
        self.root = root
        self.store = store
        self.full = full
        self.env = env
        self.target = Path(env.get('CARGO_TARGET_DIR', root / 'target'))
        self.python = env.get('PYTHON', sys.executable)
        self.lock = threading.Lock()
        self.commit = subprocess.run(['git', 'rev-parse', 'HEAD'], cwd=root, capture_output=True,
                                     text=True).stdout.strip()

    def run_command(self, stage, env):
        command = expand(stage.command, self.root, self.target)
        result = subprocess.run(command, cwd=self.root, env=env, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT)
        return result.returncode, ('+ ' + ' '.join(command) + '\n').encode() + result.stdout

    def progress(self, stage, status):
        with self.lock:
            print(f'gate: {stage.name} {status}', file=sys.stderr, flush=True)

    def stage_key(self, stage, files, environment, products):
        if stage.kind == 'python':
            closure = python_closure(self.root, self.root / stage.script, files)
            literals = python_literals(self.root / name for name in (closure or files) if name.endswith('.py'))
            narrowing = narrow(files, literals, python_closure=closure)
            include = (narrowing.include if closure is None else
                       lambda name: narrowing.include(name) and not foreign_python(name, closure))
        elif stage.kind == 'product':
            closure = python_closure(self.root, self.root / stage.script, files)
            literals = python_literals(self.root / name for name in (closure or files) if name.endswith('.py'))
            runs_cargo = 'cargo' in literals
            narrowing = narrow(files, literals, roots=PRODUCT_EXCLUDED, sources=not runs_cargo,
                               python_closure=closure)
            include = (narrowing.include if closure is None else
                       lambda name: narrowing.include(name) and not foreign_python(name, closure))
        else:
            narrowing = narrow(files, set())
            include = narrowing.include
        stage.narrowing = narrowing.kept_roots
        inputs, count = digest_files(files, include)
        material = {'stage': stage.name, 'command': stage.command, 'environment': environment,
                    'inputs': inputs, 'products': products if stage.kind == 'product' else None,
                    'root': str(self.root) if stage.kind == 'product' else None}
        return sha_bytes(canonical(material)), count

    def execute(self, stage, files, environment, products, env=None):
        env = self.env if env is None else env
        if stage.mode == 'keyed':
            stage.key, count = self.stage_key(stage, files, environment, products)
            stored = None if self.full else self.store.lookup(stage.name, stage.key)
            if stored is not None:
                entry = self.store.entry(stage.name, stage.key)
                for relative in stored.get('outputs', {}):
                    destination = self.root / relative
                    destination.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(entry / 'outputs' / relative, destination)
                stage.log = (entry / 'log.txt').read_bytes()
                stage.status = 'reused'
                stage.source = {'commit': stored.get('commit'), 'store': str(entry),
                                'log_sha256': stored['log']['sha256']}
                self.progress(stage, 'reused')
                return True
        self.progress(stage, 'running')
        if stage.name == 'native-probe':
            code, stage.log = native_probe(self.root, env)
        else:
            code, stage.log = self.run_command(stage, env)
        stage.status = 'ran' if code == 0 else 'failed'
        self.progress(stage, stage.status)
        if code == 0 and stage.mode == 'keyed':
            outputs = report_outputs(self.root, self.root / stage.report) if stage.report else ()
            entry = self.store.save(stage.name, stage.key, {
                'commit': self.commit, 'finished_at': datetime.now(timezone.utc).isoformat(),
                'root': str(self.root)}, stage.log, outputs)
            stage.source = {'commit': self.commit, 'store': str(entry), 'log_sha256': sha_bytes(stage.log)}
        return code == 0

    def crate_data(self, files):
        """Per workspace package: the data digest from the literals of its own and its dependencies' code."""
        import tomllib
        packages = {}
        for manifest in [*self.root.glob('crates/*/Cargo.toml'), self.root / 'xtask/Cargo.toml']:
            if not manifest.is_file():
                continue
            value = tomllib.loads(manifest.read_text())
            dependencies = set()
            for section in ('dependencies', 'dev-dependencies', 'build-dependencies'):
                dependencies.update(value.get(section, {}))
            for target in value.get('target', {}).values():
                for section in ('dependencies', 'dev-dependencies', 'build-dependencies'):
                    dependencies.update(target.get(section, {}))
            packages[value['package']['name']] = (str(manifest.parent.relative_to(self.root)) + '/', dependencies)
        digests = {}
        self.crate_inputs = {}
        for name in packages:
            closure, stack = set(), [name]
            while stack:
                current = stack.pop()
                if current in closure or current not in packages:
                    continue
                closure.add(current)
                stack.extend(packages[current][1])
            prefixes = tuple(packages[member][0] for member in closure)
            literals = rust_literals(self.root, {f: v for f, v in files.items() if f.startswith(prefixes)})
            selected = narrow(files, literals, roots=RUST_EXCLUDED, sources=True)
            digests[name], count = digest_files(files, selected.include)
            self.crate_inputs[name] = {'data_digest': digests[name], 'files': count,
                                      'dependencies': sorted(closure),
                                      'restored_roots': sorted(set(selected.kept_roots)),
                                      'restored_files': sorted(selected.kept_files)}
        return digests

    def runner_environment(self, files, environment, events):
        triple = re.search(r'^host: (.+)$', environment['rustc'], re.M)
        narrowing = narrow(files, rust_literals(self.root, files), roots=RUST_EXCLUDED, sources=True)
        data, count = digest_files(files, narrowing.include)
        data_map = Path(str(events) + '.crates.json')
        data_map.write_text(json.dumps(self.crate_data(files), sort_keys=True))
        Path(str(events) + '.inputs.json').write_text(json.dumps(self.crate_inputs, sort_keys=True))
        variable = 'CARGO_TARGET_' + (triple[1] if triple else 'unknown').upper().replace('-', '_') + '_RUNNER'
        rust_environment = {**environment, 'RUST_TEST_THREADS': self.env.get('RUST_TEST_THREADS')}
        return {variable: f'{self.python} -B {self.root / "tools/gate_runner.py"}',
                'RAVA_GATE_STORE': str(self.store.path), 'RAVA_GATE_DATA': data,
                'RAVA_GATE_DATA_MAP': str(data_map),
                'RAVA_GATE_KEY_ENVIRONMENT': sha_bytes(canonical(rust_environment)),
                'RAVA_GATE_COMMIT': self.commit, 'RAVA_GATE_ROOT': str(self.root),
                'RAVA_GATE_EVENTS': str(events), 'RAVA_GATE_FULL': '1' if self.full else ''}

    def run(self, summary_path=None):
        files = tracked_files(self.root)
        environment = key_environment(self.env)
        rows = stages(self.root, self.python)
        ordered = list(rows)
        by_name = {stage.name: stage for stage in rows}
        ok = True
        for name in ('python-version', 'editor', 'build', 'fmt', 'clippy', 'rust-test-build'):
            ok = self.execute(by_name[name], files, environment, None) and ok
            if not ok:
                break
        events = Path(tempfile.mkstemp(prefix='gate-events-', suffix='.jsonl')[1])
        if ok:
            products = {name: sha_file(self.target / 'debug' / name) for name in PRODUCT}
            runner = self.runner_environment(files, environment, events)
            product_slots = threading.Semaphore(PRODUCT_WORKERS)
            results = {}

            def cargo_chain():
                passed = self.execute(by_name['rust-test'], files, environment, products, {**self.env, **runner})
                for name in ('rust-doc', 'launch-capture'):
                    passed = self.execute(by_name[name], files, environment, products) and passed
                return passed

            def product(stage):
                with product_slots:
                    return self.execute(stage, files, environment, products)

            # Timing-sensitive product checks run after the six-thread Rust run, two at a time;
            # sharing a loaded machine with it made their per-process deadlines expire.
            with ThreadPoolExecutor(max_workers=WORKERS) as pool:
                futures = {'cargo': pool.submit(cargo_chain)}
                for stage in rows:
                    if (stage.status != 'pending' or stage.kind == 'product'
                            or stage.name in ('rust-test', 'rust-doc', 'launch-capture')):
                        continue
                    futures[stage.name] = pool.submit(self.execute, stage, files, environment, products)
                for name, future in futures.items():
                    results[name] = future.result()
            with ThreadPoolExecutor(max_workers=PRODUCT_WORKERS) as pool:
                futures = {stage.name: pool.submit(product, stage) for stage in rows
                           if stage.status == 'pending' and stage.kind == 'product'
                           and stage.name != 'complete-programs'}
                for name, future in futures.items():
                    results[name] = future.result()
            # This product prepares a Cargo test executable. Keep that preparation
            # outside the other products' frozen compiler/runtime intervals.
            complete = by_name['complete-programs']
            results[complete.name] = product(complete)
            ok = all(results.values())
        executables = [json.loads(line) for line in events.read_text().splitlines() if line.strip()]
        events.unlink(missing_ok=True)
        Path(str(events) + '.crates.json').unlink(missing_ok=True)
        for stage in ordered:
            if stage.status == 'pending':
                continue
            sys.stdout.buffer.write(stage.log)
            if stage.status == 'reused':
                sys.stdout.write(f'gate: reused {stage.name} from {stage.source["commit"]} ({stage.key})\n')
        if ok:
            print(COMPLETED)
        sys.stdout.flush()
        summary = {'schema': SUMMARY_SCHEMA, 'version': 1, 'commit': self.commit, 'full': self.full,
                   'status': 'passed' if ok else 'failed', 'store': str(self.store.path),
                   'stages': [{'name': stage.name, 'mode': stage.mode, 'status': stage.status, 'key': stage.key,
                               'source': stage.source, 'kept_exclusions': stage.narrowing}
                              for stage in ordered],
                   'rust_executables': executables}
        if summary_path is not None:
            Path(summary_path).write_text(json.dumps(summary, indent=2) + '\n')
        return 0 if ok else 1


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--full', action='store_true', help='ignore stored results; still store new ones')
    parser.add_argument('--summary', type=Path, help='write the stage summary JSON here')
    args = parser.parse_args(argv)
    env = dict(os.environ)
    store = Store(env.get(STORE_VARIABLE) or DEFAULT_STORE)
    return Gate(ROOT, store, args.full, env).run(args.summary)


if __name__ == '__main__':
    raise SystemExit(main())
