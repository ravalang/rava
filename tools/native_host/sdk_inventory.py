"""The adapter SDK closure's inventory (Design 111, decision 3).

`rava.native.sdk-inventory` lists every regular file of a closure made by
make_sdk.py. A host's trust root (setup_trust_root.py) and a release
(release.py) compute it the same way, so both identify one SDK by one digest:
the composition configuration's `Toolchain.native_sdk`.
"""
import hashlib
import json
from pathlib import Path

TARGET = 'aarch64-apple-darwin'


def canonical(value):
    return (json.dumps(value, sort_keys=True, separators=(',', ':'), ensure_ascii=True) + '\n').encode()


def file_row(root, relative):
    path = Path(root) / relative
    data = path.read_bytes()
    return {'digest': hashlib.sha256(data).hexdigest(), 'executable': bool(path.stat().st_mode & 0o111),
            'length': len(data), 'path': relative}


def record(root, target=TARGET):
    """The inventory record of the closure at `root`; links and .DS_Store are not part of it."""
    root = Path(root)
    files = sorted((file_row(root, path.relative_to(root).as_posix())
                    for path in root.rglob('*')
                    if path.is_file() and not path.is_symlink() and path.name != '.DS_Store'),
                   key=lambda row: row['path'])
    return {'contract': 1, 'files': files, 'schema': 'rava.native.sdk-inventory', 'target': target,
            'version': 1}


def digest(value):
    """The record's identity: SHA-256 of its canonical bytes."""
    return hashlib.sha256(canonical(value)).hexdigest()
