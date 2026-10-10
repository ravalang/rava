#!/usr/bin/env python3
"""Cargo test runner for the incremental gate (Design 107, decision 5).

Cargo invokes this as `runner <test executable> [arguments]` with the executable's normal test
environment. A stored pass for the same executable bytes, arguments, data inputs and key
environment is replayed; otherwise the executable runs and a pass is stored.
"""
from __future__ import annotations

from datetime import datetime, timezone
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from gate import Store, canonical, sha_bytes, sha_file  # noqa: E402

HASH_SUFFIX = re.compile(r'-[0-9a-f]{16}$')


def record(event):
    events = os.environ.get('RAVA_GATE_EVENTS')
    if events:
        with open(events, 'a') as stream:
            stream.write(json.dumps(event, sort_keys=True) + '\n')


def package_data():
    """The data digest for the package Cargo is testing, or the workspace-wide digest."""
    try:
        digests = json.loads(Path(os.environ['RAVA_GATE_DATA_MAP']).read_text())
        return digests[os.environ['CARGO_PKG_NAME']]
    except (KeyError, OSError, ValueError):
        return os.environ['RAVA_GATE_DATA']


def main(argv):
    executable, arguments = Path(argv[1]), argv[2:]
    root = Path(os.environ['RAVA_GATE_ROOT'])
    store = Store(os.environ['RAVA_GATE_STORE'])
    stage = 'rust-test:' + HASH_SUFFIX.sub('', executable.name)
    cwd = Path.cwd()
    env = dict(os.environ)
    key = sha_bytes(canonical({
        'threads': env.get('RUST_TEST_THREADS'),
        'stage': stage, 'executable': sha_file(executable), 'arguments': arguments,
        'cwd': str(cwd.relative_to(root)) if cwd.is_relative_to(root) else str(cwd),
        'data': package_data(), 'environment': os.environ['RAVA_GATE_KEY_ENVIRONMENT']}))
    stored = None if os.environ.get('RAVA_GATE_FULL') else store.lookup(stage, key)
    if stored is not None:
        entry = store.entry(stage, key)
        sys.stdout.buffer.write((entry / 'log.txt').read_bytes())
        if 'stderr.txt' in stored.get('outputs', {}):
            sys.stderr.buffer.write((entry / 'outputs/stderr.txt').read_bytes())
        sys.stdout.flush()
        sys.stderr.flush()
        record({'name': stage, 'key': key, 'status': 'reused', 'source': stored.get('commit')})
        return 0
    result = subprocess.run([str(executable), *arguments], stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
    sys.stdout.buffer.write(result.stdout)
    sys.stderr.buffer.write(result.stderr)
    sys.stdout.flush()
    sys.stderr.flush()
    status = 'ran' if result.returncode == 0 else 'failed'
    if result.returncode == 0:
        with tempfile.NamedTemporaryFile(prefix='gate-stderr-', delete=False) as stream:
            stream.write(result.stderr)
        try:
            store.save(stage, key, {'commit': os.environ.get('RAVA_GATE_COMMIT'), 'root': str(root),
                                    'finished_at': datetime.now(timezone.utc).isoformat()},
                       result.stdout, [('stderr.txt', stream.name)])
        finally:
            os.unlink(stream.name)
    record({'name': stage, 'key': key, 'status': status, 'source': os.environ.get('RAVA_GATE_COMMIT')})
    return result.returncode


if __name__ == '__main__':
    raise SystemExit(main(sys.argv))
