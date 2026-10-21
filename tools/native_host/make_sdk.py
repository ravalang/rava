#!/usr/bin/env python3
"""Create the adapter SDK source closure (Design 111, decision 3).

The closure is a verbatim subset of a Rava source tree, so a composition
builds the runtime with the same Standard bridge identity as the paired
compiler:

  Cargo.toml, Cargo.lock, rust-toolchain.toml   the workspace manifests
  stdlib/                                         the bundled library inputs
  every file stdlib/compiler-sources.json names   the compiler identity inputs
  every file stdlib/bridge-sources.json names     the Standard bridge identity inputs
  crates/<crate>/                                 rava-runtime, rava-adapter-sdk
                                                  and the local crates they build
  vendor/                                         their registry packages for every
                                                  platform, vendored by Cargo
  vendor/index.json                               rava.native.vendor-index

Crate manifests keep their workspace inheritance; Cargo resolves it through
the copied root manifest even though most workspace members are absent.
Nothing is downloaded: every package must already be in the Cargo cache.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOTS = ('rava-runtime', 'rava-adapter-sdk')
TARGET = 'aarch64-apple-darwin'


def lock_packages(text):
    """The [[package]] tables of a Cargo.lock: each key = "value" line of a block.
    Python 3.9 has no tomllib, and these tables hold only strings and lists."""
    packages, current = [], None
    for line in text.splitlines():
        if line == '[[package]]':
            current = {}
            packages.append(current)
        elif current is not None and ' = "' in line and line.endswith('"'):
            key, value = line.split(' = "', 1)
            current[key] = value[:-1]
        elif not line.strip():
            current = None
    return packages


def canonical(value):
    return (json.dumps(value, sort_keys=True, separators=(',', ':'), ensure_ascii=True) + '\n').encode()


def run(arguments, cwd, environment):
    result = subprocess.run(arguments, cwd=cwd, env=environment, capture_output=True, text=True)
    if result.returncode != 0:
        raise SystemExit(f"{' '.join(map(str, arguments))} failed:\n{result.stderr}")
    return result.stdout


def local_closure(workspace, environment):
    """The local crates rava-runtime and rava-adapter-sdk build from."""
    metadata = json.loads(run(['cargo', 'metadata', '--format-version', '1', '--frozen', '--offline',
                               '--filter-platform', TARGET], workspace, environment))
    packages = {p['id']: p for p in metadata['packages']}
    nodes = {n['id']: n for n in metadata['resolve']['nodes']}
    stack = [p['id'] for p in metadata['packages'] if p['name'] in ROOTS and p['source'] is None]
    seen = set()
    while stack:
        current = stack.pop()
        if current in seen:
            continue
        seen.add(current)
        for dependency in nodes[current]['deps']:
            if any(kind['kind'] in (None, 'build') for kind in dependency['dep_kinds']):
                stack.append(dependency['pkg'])
    crates = sorted({Path(packages[i]['manifest_path']).parent for i in seen if packages[i]['source'] is None})
    return [crate.relative_to(workspace) for crate in crates]


def tracked(workspace, paths):
    """Tracked and untracked files that Git does not ignore, as they are on disk."""
    output = run(['git', 'ls-files', '-z', '--cached', '--others', '--exclude-standard', '--deduplicate',
                  '--', *map(str, paths)], workspace, None)
    return sorted(path for path in output.split('\0') if path and (workspace / path).is_file())


def copy(workspace, output, relative):
    source = workspace / relative
    destination = output / relative
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, destination)
    if os.access(source, os.X_OK):
        os.chmod(destination, 0o755)
    else:
        os.chmod(destination, 0o644)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--workspace', required=True, help='the Rava source tree')
    parser.add_argument('--output', required=True, help='new directory for the closure')
    parser.add_argument('--toolchain', default='1.96.0')
    args = parser.parse_args(argv)
    workspace = Path(args.workspace).resolve()
    output = Path(args.output)
    if output.exists():
        raise SystemExit(f'{output} already exists')
    environment = dict(os.environ, RUSTUP_TOOLCHAIN=args.toolchain, CARGO_NET_OFFLINE='true')
    crates = local_closure(workspace, environment)
    identity = json.loads((workspace / 'stdlib/compiler-sources.json').read_text())
    bridge = json.loads((workspace / 'stdlib/bridge-sources.json').read_text())
    files = set(tracked(workspace, [*crates, 'stdlib']))
    files |= {'Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml'}
    files |= set(identity['compiler']) | set(identity['catalog']) | set(bridge['sources'])
    output.mkdir(parents=True)
    for relative in sorted(files):
        copy(workspace, output, relative)
    # Vendor every registry package the closure needs, for every platform,
    # from a probe crate that depends on the two roots inside the copy.
    with tempfile.TemporaryDirectory() as directory:
        probe = Path(directory) / 'probe'
        (probe / 'src').mkdir(parents=True)
        (probe / 'src/lib.rs').write_text('')
        dependencies = ''.join(f'{root} = {{ path = {json.dumps(str((output / "crates" / root).resolve()))} }}\n'
                               for root in ROOTS)
        (probe / 'Cargo.toml').write_text('[package]\nname = "rava-sdk-probe"\nversion = "0.0.0"\nedition = "2024"\n'
                                          f'publish = false\n\n[dependencies]\n{dependencies}\n[workspace]\n\n'
                                          # The workspace's SQLite package copy, which the closure carries.
                                          '[patch.crates-io]\nlibsqlite3-sys = { path = '
                                          f'{json.dumps(str((output / "third-party/libsqlite3-sys").resolve()))} }}\n')
        shutil.copyfile(workspace / 'Cargo.lock', probe / 'Cargo.lock')
        # Pruning the copied lock keeps every pinned version.
        run(['cargo', 'metadata', '--format-version', '1', '--offline', '--manifest-path',
             str(probe / 'Cargo.toml')], probe, environment)
        run(['cargo', 'vendor', '--offline', '--locked', '--versioned-dirs', '--manifest-path',
             str(probe / 'Cargo.toml'), str(output / 'vendor')], probe, environment)
        lock = lock_packages((probe / 'Cargo.lock').read_text())
    packages = sorted(({'checksum': p['checksum'], 'name': p['name'], 'version': p['version']}
                       for p in lock if p.get('source', '').startswith('registry+')),
                      key=lambda p: (p['name'], p['version']))
    (output / 'vendor/index.json').write_bytes(canonical({
        'packages': packages, 'schema': 'rava.native.vendor-index', 'version': 1}))
    count = sum(1 for path in output.rglob('*') if path.is_file())
    size = sum(path.stat().st_size for path in output.rglob('*') if path.is_file())
    print(json.dumps({'output': str(output), 'crates': [str(c) for c in crates],
                      'vendored_packages': len(packages), 'files': count, 'bytes': size}, indent=2))
    return 0


if __name__ == '__main__':
    sys.exit(main())
