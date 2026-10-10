#!/usr/bin/env python3
"""Reuse finished native qualification steps by key (Design 107, decision 7).

Native evidence names the folder it was produced in, so a matching earlier step is reused in
place: the store records the step's output folder and the SHA-256 of its receipt, and a later
step with the same key returns that folder instead of producing another.
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from gate import (DEFAULT_STORE, STORE_VARIABLE, canonical, digest_files, key_environment, narrow,  # noqa: E402
                  sha_bytes, sha_file, tracked_files)

SCHEMA = 'rava.gate-native-step'
DYLD = Path('/System/Volumes/Preboot/Cryptexes/OS/System/Library/dyld/dyld_shared_cache_arm64e')


def header_digest(path, size=64 * 1024):
    """The shared-cache header carries its UUID; a changed OS cache changes this digest."""
    try:
        with Path(path).open('rb') as stream:
            return sha_bytes(stream.read(size))
    except OSError:
        return None


def native_identity(plan):
    """Tool, SDK and OS identity for the macOS native profiles."""
    native = plan['macos']['native']
    tools = {name: sha_file(Path(native['tool']) / entry) for name, entry in sorted(native['entries'].items())
             if (Path(native['tool']) / entry).is_file()}
    sdk = Path(native['sysroot']) / 'SDKSettings.json'
    resource = Path(native['resource'])
    return {'tools': tools, 'sdk': sha_file(sdk) if sdk.is_file() else None,
            'resource': sorted(str(path.relative_to(resource)) for path in resource.rglob('*')
                               if path.is_file())[:4096] if resource.is_dir() else None,
            'dyld_cache': header_digest(DYLD)}


def source_digest(root):
    files = tracked_files(root)
    return digest_files(files, narrow(files, set()).include)[0]


def step_key(step, material):
    return sha_bytes(canonical({'step': step, **material}))


def record_path(store, step, key):
    return Path(store) / 'native' / step / (key + '.json')


def lookup(store, step, key):
    """The earlier output folder for this key, if its receipt is unchanged; otherwise None."""
    path = record_path(store, step, key)
    try:
        value = json.loads(path.read_bytes())
        receipt = Path(value['receipt']['path'])
        if (value.get('schema') != SCHEMA or value.get('step') != step or value.get('key') != key
                or not receipt.is_file() or sha_file(receipt) != value['receipt']['sha256']):
            return None
        return value
    except (OSError, ValueError, KeyError, TypeError):
        return None


def save(store, step, key, output, receipt, commit):
    path = record_path(store, step, key)
    path.parent.mkdir(parents=True, exist_ok=True)
    value = {'schema': SCHEMA, 'version': 1, 'step': step, 'key': key, 'output': str(output),
             'receipt': {'path': str(receipt), 'sha256': sha_file(receipt)}, 'commit': commit,
             'recorded_at': datetime.now(timezone.utc).isoformat()}
    temporary = path.with_suffix('.tmp-' + str(os.getpid()))
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + '\n')
    os.replace(temporary, path)
    return value


def run_or_reuse(store, step, material, output, receipt_name, command, commit, accept, full=False, env=None):
    """Return (status, output folder). `accept(receipt_path)` decides whether a fresh run passed.

    A fresh run gets `env`, the environment its key material describes; None inherits this process's.
    """
    key = step_key(step, material)
    stored = None if full else lookup(store, step, key)
    if stored is not None:
        return 'reused', Path(stored['output']), key
    result = subprocess.run(command, env=env)
    receipt = Path(output) / receipt_name
    if result.returncode == 0 and receipt.is_file() and accept(receipt):
        save(store, step, key, output, receipt, commit)
        return 'ran', Path(output), key
    return 'failed', Path(output), key


def main(argv=None):
    """Command-line use: print the key material digest for a plan, for pipeline scripts."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--workspace', type=Path, required=True)
    parser.add_argument('--plan', type=Path, required=True)
    args = parser.parse_args(argv)
    plan = json.loads(args.plan.read_text())
    env = dict(os.environ)
    material = {'source': source_digest(args.workspace), 'environment': key_environment(env),
                'native': native_identity(plan)}
    print(json.dumps({'store': env.get(STORE_VARIABLE) or str(DEFAULT_STORE),
                      'native_key': step_key('native', material)}, indent=2))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
