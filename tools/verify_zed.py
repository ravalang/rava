"""Required editor gate: maintained corpus, queries, manifest, launcher and WASI."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
from release_editor import prepare

ROOT = Path(__file__).resolve().parent.parent
FAMILIES = {'brackets', 'highlights', 'indents', 'injections', 'outline', 'overrides', 'runnables', 'textobjects'}


def inventory(root):
    paths = sorted([*root.glob('examples/**/*.rava'), *root.glob('docs/spec/v0.1/examples/*.rava')])
    queries = root / 'editors/zed-rava/languages/rava'
    if len(paths) < 96:
        raise ValueError('editor corpus requires at least the 96 maintained sources')
    if {p.stem for p in queries.glob('*.scm')} != FAMILIES:
        raise ValueError('editor query families differ from the eight required families')
    corpus = root / 'editors/tree-sitter-rava/test/corpus'
    if not any(corpus.glob('*.txt')):
        raise ValueError('conventional Tree-sitter corpus is empty')
    return paths, queries



def tree_sitter_environment(directory):
    """Give this gate its own compiled grammar cache and retain caller settings."""
    cache = Path(directory) / 'tree-sitter-lib'
    cache.mkdir(mode=0o700)
    environment = os.environ.copy()
    environment['TREE_SITTER_LIBDIR'] = str(cache)
    return environment


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--tree-sitter', type=Path, default=Path(os.environ.get('RAVA_TREE_SITTER', ROOT / 'target/verification-tools/tree-sitter')))
    parser.add_argument('--report', type=Path, required=True)
    a = parser.parse_args(argv)
    root = ROOT
    tool = a.tree_sitter.resolve()
    pin = json.loads((root / 'tools/verification_tools.json').read_text())['tree_sitter']['version']
    if not tool.is_file():
        raise ValueError('Tree-sitter is required. Run python3 -B tools/install_tree_sitter.py explicitly, or set RAVA_TREE_SITTER to the pinned CLI.')
    version = subprocess.check_output([tool, '--version'], text=True).strip()
    if version.split()[1] != pin:
        raise ValueError('Tree-sitter version differs from pinned ' + pin)
    paths, queries = inventory(root)
    grammar = root / 'editors/tree-sitter-rava'
    rows = []
    with tempfile.TemporaryDirectory(prefix='rava-zed-') as directory:
        temp = Path(directory)
        environment = tree_sitter_environment(temp)
        config = temp / 'config.json'
        config.write_text(json.dumps({'parser-directories': [str(root / 'editors')]}))
        def command(name, arguments, cwd, timeout=180):
            result = subprocess.run(list(map(str, arguments)), cwd=cwd, capture_output=True, text=True, timeout=timeout, env=environment)
            row = {'check': name, 'command': list(map(str, arguments)), 'exit_code': result.returncode, 'stdout': result.stdout, 'stderr': result.stderr}
            rows.append(row)
            if result.returncode != 0: raise ValueError(row)
            return result.stdout
        def tree(name, arguments):
            return command(name, [tool, *arguments, '--config-path', config], grammar)
        tree('conventional-corpus', ['test'])
        tree('maintained-corpus', ['parse', '--quiet', *paths])
        for query in sorted(queries.glob('*.scm')):
            tree(query.stem, ['query', '--quiet', query, *paths])
        qualified = temp / 'qualified.rava'
        qualified.write_text(
            'public rule positive for Int =\n'
            '  it > 0\n\n'
            '# The next declaration returns to the source indentation.\n'
            'def main() ret Bool =\n'
            '  let codec be Codecs.ValueCodec {decode: true}\n'
            '  let path be Codecs.CodecPathSegment.Field with "limit"\n'
            '  return when Codecs.FieldIssue.Required\n'
            '    is Codecs.FieldIssue.Required then\n'
            '      yield true\n'
            '    otherwise\n'
            '      yield false\n')
        tree('qualified-rule-layout', ['parse', '--quiet', qualified])
        captures = tree('qualified-variant-captures',
                        ['query', '--captures', queries / 'highlights.scm', qualified])
        for kind, line, column, name in (
            ('type', 5, 15, 'Codecs.ValueCodec'),
            ('constructor', 6, 14, 'Codecs.CodecPathSegment.Field'),
            ('constructor', 7, 14, 'Codecs.FieldIssue.Required'),
            ('type', 8, 7, 'Codecs.FieldIssue.Required'),
        ):
            if not any(f' - {kind}, start: ({line}, {column}),' in row
                       and f'text: `{name}`' in row for row in captures.splitlines()):
                raise ValueError(f'qualified {kind} highlight missing: {name}')
        main = tree('main-runnable', ['query', '--captures', queries / 'runnables.scm', root / 'examples/complete/tree-walk.rava'])
        if ' - run,' not in main or 'text: `main`' not in main: raise ValueError('main runnable capture missing')
        helper = temp / 'helper.rava'
        helper.write_text('def helper() ret Int =\n  return 42\n')
        if ' - run,' in tree('helper-not-runnable', ['query', '--captures', queries / 'runnables.scm', helper]): raise ValueError('helper incorrectly runnable')
        captures = tree('embedded-formats', ['query', '--captures', queries / 'injections.scm', root / 'docs/spec/v0.1/examples/10-native-content.rava'])
        if captures.count('injection.content') != 4: raise ValueError('embedded-format captures differ')
        # Exercise the shipping manifest preparation in a fresh directory only.
        bundle = (temp / 'editor').resolve()
        ignore = shutil.ignore_patterns('target', '.git', 'extension.toml', 'extension.wasm')
        shutil.copytree(root / 'editors/zed-rava', bundle / 'zed-rava', ignore=ignore)
        shutil.copytree(grammar, bundle / 'tree-sitter-rava', ignore=ignore)
        extension = prepare(bundle)
        manifest = (extension / 'extension.toml').read_text()
        if '@@' in manifest or (bundle / 'grammar-local').as_uri() not in manifest:
            raise ValueError('prepared manifest identity differs')
        rows.append({'check': 'isolated-shipping-manifest', 'exit_code': 0})
        manifest = root / 'editors/zed-rava/Cargo.toml'
        command('extension-format', ['cargo', 'fmt', '--manifest-path', manifest, '--', '--check'], root)
        command('manifest-and-launcher-tests', ['cargo', 'test', '--manifest-path', manifest, '--offline', '--locked'], root, 600)
        command('wasi-extension', ['cargo', 'build', '--manifest-path', manifest, '--target', 'wasm32-wasip2', '--release', '--offline', '--locked'], root, 600)
        metadata = json.loads(command('extension-artifact-location', ['cargo', 'metadata', '--manifest-path', manifest, '--offline', '--locked', '--no-deps', '--format-version', '1'], root))
        wasm = Path(metadata['target_directory']) / 'wasm32-wasip2/release/zed_rava.wasm'
        data = wasm.read_bytes()
        if len(data) <= 8 or data[:4] != b'\0asm': raise ValueError('WASI artifact is missing or invalid')
    record = {'status': 'passed', 'tree_sitter': version, 'source_files': len(paths), 'query_families': len(FAMILIES), 'checks': rows,
              'wasm': {'bytes': len(data), 'sha256': hashlib.sha256(data).hexdigest()},
              'source_sha256': {str(p.relative_to(root)): hashlib.sha256(p.read_bytes()).hexdigest() for p in [grammar / 'grammar.js', grammar / 'src/parser.c', grammar / 'src/scanner.c', *sorted(queries.glob('*.scm'))]}}
    a.report.parent.mkdir(parents=True, exist_ok=True)
    a.report.write_text(json.dumps(record, indent=2) + '\n')
    print('Editor gate passed:', len(paths), 'sources, eight query families, conventional corpus, manifest/launcher and WASI')
    return 0


if __name__ == '__main__': raise SystemExit(main())
