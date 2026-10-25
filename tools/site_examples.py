#!/usr/bin/env python3
"""Check every Rava example on the site (Design 134, decision 2).

Examples come from two places:

* Guides and specification pages keep fenced Rava blocks, so the Markdown still reads on its
  own. Every ```rava block is extracted and checked; ```rava illustrative blocks are displayed
  without a compile claim. A page can show a package: a ```toml manifest whose [modules] table
  lists files, followed by one block per file, named by a first line `# models.rava` or by the
  paragraph `models.rava`: just before it. Those blocks are written to the manifest's paths and
  checked, and run, together.
* Pages written for the site (site/content) hold no code. They include a file with
  <!-- example: examples/learn/00/hello.rava -->, or a project with a path ending in rava.toml.
  A fenced Rava block there is an error.

Each example is checked with `rava check` and, when its entry takes no parameters, run with
`rava run` in an empty temporary folder with a time limit and no grants. The results, the
toolchain release and the outputs are written to site/generated/examples.json for the build.
A missing file, a path outside the repository, a block that does not compile and is not
illustrative, or a run that fails is an error.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import tomllib

FENCE = re.compile(r'^```([^\n`]*)\n(.*?)^```[ \t]*$', re.M | re.S)
DIRECTIVE = re.compile(r'<!--\s*example:\s*([^\s>]+)\s*-->')
ENTRY_WITHOUT_PARAMETERS = re.compile(r'^(?:public\s+)?def\s+main\s*\(\s*\)', re.M)
FILE_COMMENT = re.compile(r'#\s*(\S+\.rava)\s*$')
FILE_PARAGRAPH = re.compile(r'`([^`\s]+\.rava)`:')
OUTPUT_LIMIT = 8 * 1024
RUN_SECONDS = 10
CHECK_SECONDS = 120
GUIDE_PAGES = ('docs/guides/*.md', 'docs/spec/v0.1/SPECIFICATION.md', 'docs/spec/v0.1/LIBRARY.md',
               'docs/spec/v0.1/STANDARD-LIBRARY.md')
CONTENT_PAGES = 'site/content/**/*.md'


def clip(text):
    if len(text) <= OUTPUT_LIMIT:
        return text
    return text[:OUTPUT_LIMIT] + '\n[output clipped]\n'


def inside(root, path):
    try:
        path.resolve().relative_to(root.resolve())
    except ValueError:
        return False
    return True


def collect(root):
    """(examples, errors). An example is {key, kind, page, path or code, illustrative}."""
    examples, errors = {}, []
    for pattern in GUIDE_PAGES:
        for page in sorted(root.glob(pattern)):
            name = page.relative_to(root).as_posix()
            index = 0
            text = page.read_text(encoding='utf-8')
            manifest = None
            for match in FENCE.finditer(text):
                words = match.group(1).split()
                if words[:1] == ['toml']:
                    manifest = package_manifest(name, match, manifest, errors)
                    continue
                if not words or words[0] != 'rava':
                    continue
                key = f'{name}#{index}'
                index += 1
                example = {'key': key, 'kind': 'inline', 'page': name, 'code': match.group(2),
                           'illustrative': 'illustrative' in words[1:]}
                file = block_file(text, match)
                if manifest and file in manifest['files'] and not example['illustrative']:
                    example['package'] = manifest
                    example['file'] = file
                examples[key] = example
    for page in sorted(root.glob(CONTENT_PAGES)):
        name = page.relative_to(root).as_posix()
        text = page.read_text(encoding='utf-8')
        for match in FENCE.finditer(text):
            if match.group(1).split()[:1] == ['rava']:
                errors.append(f'{name}: a fenced Rava block; include an executed file with <!-- example: PATH -->')
        for match in DIRECTIVE.finditer(text):
            relative = match.group(1)
            path = root / relative
            key = f'file:{relative}'
            if not inside(root, path):
                errors.append(f'{name}: {relative} is outside the repository')
            elif not path.is_file():
                errors.append(f'{name}: {relative} does not exist')
            elif path.suffix != '.rava' and path.name != 'rava.toml':
                errors.append(f'{name}: {relative} is neither a .rava file nor a rava.toml')
            else:
                examples.setdefault(key, {'key': key, 'kind': 'file', 'page': name, 'path': relative,
                                          'illustrative': False})
    for members in packages(examples).values():
        shown = [member['file'] for member in members]
        missing = sorted(set(members[0]['package']['files']) - set(shown))
        if missing:
            errors.append(f"{members[0]['page']}: the package lists {', '.join(missing)} but shows no block for it")
        for file in sorted({file for file in shown if shown.count(file) > 1}):
            errors.append(f"{members[0]['page']}: the package shows {file} more than once")
    return examples, errors


def packages(examples):
    """The blocks of each package, by the package's key, in page order."""
    found = {}
    for example in examples.values():
        if 'package' in example:
            found.setdefault(example['package']['key'], []).append(example)
    return found


def package_manifest(page, match, current, errors):
    """The package a ```toml block declares, or the current one if it declares none."""
    try:
        data = tomllib.loads(match.group(2))
    except tomllib.TOMLDecodeError:
        return current
    modules = data.get('modules')
    if not isinstance(modules, dict) or not modules:
        return current
    files = {}
    for path in modules.values():
        parts = Path(str(path)).parts
        if Path(str(path)).is_absolute() or '..' in parts:
            errors.append(f'{page}: the manifest lists {path}, outside its folder')
            return None
        files[str(path)] = None
    return {'key': f'{page}@{match.start()}', 'manifest': match.group(2), 'files': list(files)}


def block_file(text, match):
    """The file a block names: a first line `# name.rava`, or a paragraph `name.rava`: before it."""
    first = match.group(2).split('\n', 1)[0]
    named = FILE_COMMENT.fullmatch(first.strip())
    if named:
        return named.group(1)
    before = text[:match.start()].rstrip().rsplit('\n\n', 1)[-1].strip()
    named = FILE_PARAGRAPH.fullmatch(before)
    return named.group(1) if named else None


def execute_package(rava, members):
    """The recorded result of each block of one package, checked and run together."""
    package = members[0]['package']
    files = sorted(package['files'])
    results = {}
    with tempfile.TemporaryDirectory(prefix='rava-site-package-') as scratch:
        scratch = Path(scratch)
        manifest = scratch / 'rava.toml'
        manifest.write_text(package['manifest'], encoding='utf-8')
        for member in members:
            target = scratch / member['file']
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(member['code'], encoding='utf-8')
        entry = next((member for member in members if ENTRY_WITHOUT_PARAMETERS.search(member['code'])), None)
        outcome = run_selection(rava, scratch, ['--manifest', str(manifest)], run=entry is not None)
        for member in members:
            result = {'kind': 'inline', 'page': member['page'], 'source': member['file'], 'package': files}
            if outcome['status'] == 'failed':
                result.update(outcome)
            elif member is entry:
                result.update(outcome)
            else:
                result['status'] = 'checked'
            results[member['key']] = result
    return results


def run_selection(rava, scratch, selection, run):
    """Check `selection` and, if `run`, run it in an empty folder: {status, detail or output}."""
    try:
        checked = subprocess.run([rava, 'check', *selection], cwd=scratch, capture_output=True,
                                 text=True, timeout=CHECK_SECONDS)
    except subprocess.TimeoutExpired:
        return {'status': 'failed', 'detail': f'check exceeded {CHECK_SECONDS} seconds'}
    if checked.returncode != 0:
        return {'status': 'failed', 'detail': clip(checked.stderr or checked.stdout)}
    if not run:
        return {'status': 'checked'}
    work = scratch / 'work'
    work.mkdir()
    try:
        ran = subprocess.run([rava, 'run', *selection], cwd=work, capture_output=True, text=True,
                             timeout=RUN_SECONDS)
    except subprocess.TimeoutExpired:
        return {'status': 'failed', 'detail': f'run exceeded {RUN_SECONDS} seconds'}
    if ran.returncode != 0:
        return {'status': 'failed', 'detail': clip(ran.stderr or ran.stdout)}
    return {'status': 'run', 'stdout': clip(ran.stdout), 'stderr': clip(ran.stderr)}


def execute(rava, root, example):
    """The recorded result of one example."""
    result = {'kind': example['kind'], 'page': example['page'], 'source': example.get('path')}
    if example['illustrative']:
        return {**result, 'status': 'illustrative'}
    with tempfile.TemporaryDirectory(prefix='rava-site-example-') as scratch:
        scratch = Path(scratch)
        if example['kind'] == 'inline':
            target = scratch / 'example.rava'
            target.write_text(example['code'], encoding='utf-8')
            code, selection = example['code'], [str(target)]
        else:
            target = root / example['path']
            code = target.read_text(encoding='utf-8')
            selection = ['--manifest', str(target)] if target.name == 'rava.toml' else [str(target)]
        if target.name == 'rava.toml':
            try:
                modules = tomllib.loads(code).get('modules', {})
                sources = [target.parent / name for name in modules.values()]
                if any(not inside(root, source) for source in sources):
                    return {**result, 'status': 'failed', 'detail': 'package source is outside the repository'}
                result['package'] = sorted(modules.values())
                run = any(ENTRY_WITHOUT_PARAMETERS.search(source.read_text(encoding='utf-8'))
                          for source in sources)
            except (OSError, TypeError, AttributeError, tomllib.TOMLDecodeError) as error:
                return {**result, 'status': 'failed', 'detail': str(error)}
        else:
            run = bool(ENTRY_WITHOUT_PARAMETERS.search(code))
        return {**result, **run_selection(rava, scratch, selection, run)}


def release(rava):
    text = subprocess.run([rava, '--version'], capture_output=True, text=True, check=True).stdout
    match = re.match(r'rava (\S+)', text)
    if not match:
        raise SystemExit(f'cannot read the release from: {text.strip()}')
    return match.group(1)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--root', type=Path, default=Path(__file__).resolve().parent.parent)
    parser.add_argument('--rava', default='rava', help='the toolchain whose release the pages show')
    parser.add_argument('--output', type=Path)
    parser.add_argument('--jobs', type=int, default=4)
    args = parser.parse_args(argv)
    root = args.root.resolve()
    output = args.output or root / 'site/generated/examples.json'
    examples, errors = collect(root)
    results = {}
    single = [example for example in examples.values() if 'package' not in example]
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        found = dict(zip((e['key'] for e in single), pool.map(lambda e: execute(args.rava, root, e), single)))
        for members in pool.map(lambda m: execute_package(args.rava, m), packages(examples).values()):
            found.update(members)
    for key in examples:
        result = results[key] = found[key]
        if result['status'] == 'failed':
            errors.append(f"{result['page']} ({key}): {result['detail'].strip().splitlines()[0] if result['detail'].strip() else 'failed'}")
    counts = {}
    for result in results.values():
        counts[result['status']] = counts.get(result['status'], 0) + 1
    if not errors:
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text(json.dumps({'release': release(args.rava), 'examples': results}, indent=1,
                                     sort_keys=True) + '\n', encoding='utf-8')
    print(json.dumps({'passed': not errors, 'examples': len(results), 'statuses': counts, 'errors': errors},
                     indent=2))
    return 0 if not errors else 1


if __name__ == '__main__':
    sys.exit(main())
