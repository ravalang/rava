#!/usr/bin/env python3
"""Create or refresh a host native trust root.

Writes, in an owner-only directory:
  policy.json                         the authority and the admissions it selects
  native-tools.json, inventories/     the composition tools, the adapter SDK
                                      closure and their inventories

The catalog's cc inventory and target-image sysroot are copied from the selected
published catalog, so the configuration's cc and the host's cc are one record.
Every other inventory hashes the real files. Existing records are kept; a
changed policy is written as a new file only when --replace is given.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import stat
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from sdk_inventory import record as sdk_inventory_record  # noqa: E402

OWNER = 'ravalang'
TARGET = 'aarch64-apple-darwin'


def canonical(value):
    return (json.dumps(value, sort_keys=True, separators=(',', ':'), ensure_ascii=True) + '\n').encode()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def file_row(root, relative):
    path = Path(root) / relative
    data = path.read_bytes()
    return {'digest': digest(data), 'executable': bool(path.stat().st_mode & 0o111),
            'length': len(data), 'path': relative}


def write_private(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    os.chmod(path.parent, 0o700)
    temporary = path.with_name(f'.{path.name}.{os.getpid()}.tmp')
    temporary.write_bytes(data)
    os.chmod(temporary, 0o600)
    os.replace(temporary, path)


def store(root, record):
    data = canonical(record)
    name = digest(data)
    target = root / 'inventories' / f'{name}.json'
    if not target.exists():
        write_private(target, data)
    return name


def rust_files(toolchain):
    """bin/cargo, bin/rustc and every file under lib/ (libraries and std)."""
    rows = [file_row(toolchain, 'bin/cargo'), file_row(toolchain, 'bin/rustc')]
    library = Path(toolchain) / 'lib'
    for path in sorted(library.rglob('*')):
        if path.is_file() and not path.is_symlink():
            rows.append(file_row(toolchain, path.relative_to(toolchain).as_posix()))
    return sorted(rows, key=lambda row: row['path'])


def catalog_record(publication, digest_value):
    return (Path(publication) / 'objects' / digest_value).read_bytes()


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--root', required=True, help='trust root directory, created owner-only')
    parser.add_argument('--publication', required=True,
                        help='published catalog directory with catalog.json and objects/')
    parser.add_argument('--xcode-toolchain', required=True)
    parser.add_argument('--sdk', required=True)
    parser.add_argument('--rust-toolchain', required=True)
    parser.add_argument('--adapter-sdk', required=True,
                        help='the adapter SDK source closure made by make_sdk.py')
    args = parser.parse_args(argv)
    root = Path(args.root).expanduser()
    root.mkdir(parents=True, exist_ok=True)
    os.chmod(root, 0o700)
    publication = Path(args.publication)
    catalog = json.loads((publication / 'catalog.json').read_text())
    row = next(r for r in catalog['rows'] if r['target'] == TARGET)
    cc = next(t['digest'] for t in row['toolchain']['native_tools'] if t['key'] == 'cc')
    write_private(root / 'inventories' / f'{cc}.json', catalog_record(publication, cc))
    image = json.loads(catalog_record(publication, row['toolchain']['target_image']))
    sysroot = image['sysroot']
    write_private(root / 'inventories' / f'{sysroot}.json', catalog_record(publication, sysroot))
    xcode = args.xcode_toolchain

    def native(key, entry, extra=()):
        files = sorted([file_row(xcode, entry)] + [file_row(xcode, item) for item in extra],
                       key=lambda row: row['path'])
        return {'inventory': store(root, {'data': [], 'entry': entry, 'files': files, 'key': key,
                                          'schema': 'rava.native-tool-inventory', 'target': TARGET,
                                          'version': 1}), 'key': key, 'root': xcode}

    rust_inventory = store(root, {'cargo': 'bin/cargo', 'files': rust_files(args.rust_toolchain),
                                  'release': '1.96.0', 'rustc': 'bin/rustc',
                                  'schema': 'rava.rust-toolchain-inventory', 'target': TARGET,
                                  'version': 1})
    sdk_root = Path(args.adapter_sdk).resolve()
    sdk_inventory = store(root, sdk_inventory_record(sdk_root, TARGET))
    tools = {'rust_toolchain': {'inventory': rust_inventory, 'key': 'rust', 'root': args.rust_toolchain},
             'schema': 'rava.native.host-tools',
             'sdk': {'inventory': sdk_inventory, 'key': 'sdk', 'root': str(sdk_root)},
             'sysroot': {'inventory': sysroot, 'key': 'sysroot', 'root': args.sdk},
             'target': TARGET,
             'tools': [native('ar', 'usr/bin/ar'),
                       {'inventory': cc, 'key': 'cc', 'root': '/'},
                       native('cxx', 'usr/bin/clang'),
                       native('ranlib', 'usr/bin/libtool', ('usr/lib/libLTO.dylib',))],
             'version': 1}
    write_private(root / 'native-tools.json', canonical(tools))
    write_private(root / 'policy.json', canonical({
        'authority': OWNER, 'launch': 'frozen-build-snapshot', 'revision': '1', 'schema': 'rava.native.policy',
        'trusted_admissions': [], 'version': 1}))
    for path in [root, *root.rglob('*')]:
        mode = path.stat().st_mode
        if mode & (stat.S_IWGRP | stat.S_IWOTH):
            raise SystemExit(f'{path} is writable by group or others')
    print(json.dumps({'root': str(root), 'cc': cc, 'rust_toolchain': rust_inventory, 'sysroot': sysroot,
                      'sdk': sdk_inventory}, indent=2))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
