#!/usr/bin/env python3
"""Inventory the pinned analysis tools and prepared Cargo/Rust archives."""
import argparse
import hashlib
import json
import os
from pathlib import Path


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--output', type=Path, required=True)
    a = p.parse_args()
    roots = [Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo')) / 'registry/cache',
             Path(os.environ.get('RUSTUP_HOME', Path.home() / '.rustup')) / 'downloads']
    rows = [{'path': str(path), 'bytes': path.stat().st_size,
             'sha256': hashlib.sha256(path.read_bytes()).hexdigest()}
            for root in roots for path in sorted(root.rglob('*')) if path.is_file()]
    a.output.parent.mkdir(parents=True, exist_ok=True)
    a.output.write_text(json.dumps({'scope': 'prepared cache inventory, including pre-existing archives',
        'bytes': sum(r['bytes'] for r in rows), 'files': rows}, indent=2) + '\n')


if __name__ == '__main__':
    main()
