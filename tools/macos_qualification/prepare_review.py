#!/usr/bin/env python3
"""Bind coordinator approval and peer review to the two actual macOS packs."""
import argparse
import hashlib
from pathlib import Path
import sys


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('workspace', 'attempt', 'approved-rows', 'coordinator', 'output',
                 'macos-publication', 'macos-store'):
        parser.add_argument('--' + name, required=True)
    parser.add_argument('--profile', choices=('development', 'release'), default='release')
    args = parser.parse_args(argv)
    workspace = Path(args.workspace).resolve(strict=True)
    attempt = Path(args.attempt).resolve(strict=True)
    output = Path(args.output).absolute()
    sys.path.insert(0, str(workspace / 'tools'))
    from qualify_stdlib import check_source
    from configuration_host.bounds import Budget, CaptureError, Limits
    from configuration_host.catalog_assembly import fields
    from configuration_host.catalog_objects import encode
    from configuration_host.catalog_publication import absolute, _write, _settle_file
    from configuration_host.execution_io import read_json, text
    from configuration_host.execution_plan import MACOS, manifest, validate
    from configuration_host.execution import verify_result
    from configuration_host.execution_platform import file_identity
    from configuration_host.inventory import Root

    def require(condition, detail):
        if not condition:
            raise CaptureError(detail)

    budget = Budget(Limits(metadata=256 * 1024 * 1024, records=262_144,
                           hash_work=64 * 1024 * 1024 * 1024,
                           namespace_work=256 * 1024 * 1024))
    budget.reserve(128 * 1024)
    coordinator = text(args.coordinator)
    require(bool(coordinator.strip()), 'supply the actual coordinator identity')
    execution_file = attempt / 'execution.json'
    execution_raw, execution = read_json(execution_file, 1024 * 1024, budget)
    fields(execution, ('schema', 'version', 'scope', 'source_commit', 'status',
                       'plan', 'source_manifest', 'platforms', 'profiles'))
    require(execution['schema'] == 'rava.macos-host-qualification-execution-result'
            and type(execution['version']) is int and execution['version'] == 1
            and execution['scope'] == 'macos-only' and execution['status'] == 'pending-review',
            'review requires a complete successful macOS execution')
    for key in ('plan', 'source_manifest'):
        fields(execution[key], ('file', 'digest', 'length'))
    source_raw, source = read_json(attempt / 'source.json', 1024 * 1024, budget)
    manifest(source)
    budget.hash(len(source_raw) + len(execution_raw))
    require(hashlib.sha256(source_raw).hexdigest() == execution['source_manifest']['digest']
            and len(source_raw) == execution['source_manifest']['length']
            and source['commit'] == execution['source_commit'], 'execution source receipt differs')
    with budget.scratch(2 * 1024 * 1024):
        check_source(workspace, source)
    plan_raw, plan = read_json(attempt / 'plan.json', 64 * 1024, budget)
    validate(plan)
    budget.hash(len(plan_raw))
    require(hashlib.sha256(plan_raw).hexdigest() == execution['plan']['digest']
            and len(plan_raw) == execution['plan']['length'] and plan['workspace'] == str(workspace),
            'execution plan differs from the selected workspace and receipt')
    require(plan['source_manifest'] == execution['source_manifest']['file'],
            'execution plan source path differs')
    original_plan_receipt = file_identity(execution['plan']['file'], budget, 64 * 1024)
    require(original_plan_receipt == {'sha256': execution['plan']['digest'], 'bytes': len(plan_raw)},
            'original plan differs from its retained execution bytes')
    source_receipt = file_identity(plan['source_manifest'], budget, 1024 * 1024)
    require(source_receipt == {'sha256': execution['source_manifest']['digest'], 'bytes': len(source_raw)},
            'original frozen source manifest differs')
    require(type(execution['platforms']) is list and len(execution['platforms']) == 1,
            'macOS execution requires exactly one platform')
    platform = verify_result(execution['platforms'][0], MACOS, source['commit'], attempt / 'macos', budget)
    profiles = platform['profiles']
    require(execution['profiles'] == profiles, 'macOS profile receipts differ')

    approvals_file = Path(args.approved_rows).absolute()
    approvals_raw, rows = read_json(approvals_file, 64 * 1024, budget)
    require(type(rows) is list and len(rows) == 2, 'supply the two exact independently reviewed macOS rows')
    for reviewed, actual in zip(rows, profiles):
        fields(reviewed, ('target', 'profile', 'pending', 'maintainer', 'reviewer'))
        fields(reviewed['pending'], ('file', 'digest', 'length'))
        require(reviewed['target'] == actual['target'] and reviewed['profile'] == actual['profile']
                and reviewed['pending'] == {'file': actual['pending'], 'digest': actual['digest'],
                                           'length': actual['length']},
                'approval must name the actual execution row and exact pending index receipt')
        require(all(type(reviewed[key]) is str and reviewed[key].strip()
                    for key in ('maintainer', 'reviewer')),
                'supply the maintainer and reviewer identities')
        require(reviewed['maintainer'] == coordinator,
                'every row requires the named coordinator approval')
    value = {'schema': 'rava.macos-retained-host-qualification-review', 'version': 1,
             'workspace': str(workspace), 'source_commit': source['commit'], 'coordinator': coordinator,
             'execution': {'file': str(execution_file),
                           'digest': hashlib.sha256(execution_raw).hexdigest(), 'length': len(execution_raw)},
             'rows': rows, 'views': [
                 {'host': 'macos', 'target': MACOS, 'profile': args.profile,
                  'destination': absolute(args.macos_publication), 'input_store': absolute(args.macos_store),
                  'input_paths': [], 'artifact_roots': []}]}
    for filename, raw in ((execution_file, execution_raw), (attempt / 'source.json', source_raw),
                          (attempt / 'plan.json', plan_raw), (approvals_file, approvals_raw)):
        budget.hash(len(raw))
        require(file_identity(filename, budget, 1024 * 1024)
                == {'sha256': hashlib.sha256(raw).hexdigest(), 'bytes': len(raw)},
                'review preparation input changed')
    require(file_identity(execution['plan']['file'], budget, 64 * 1024) == original_plan_receipt,
            'original plan changed during review preparation')
    require(file_identity(plan['source_manifest'], budget, 1024 * 1024) == source_receipt,
            'original frozen source manifest changed during review preparation')
    verify_result(platform, MACOS, source['commit'], attempt / 'macos', budget)
    with budget.scratch(2 * 1024 * 1024):
        check_source(workspace, source)
    encoded = encode(value, budget, 64 * 1024)
    try:
        with Root(output.parent, budget) as parent:
            parent.verify_root()
            revision = _write(parent.fd, output.name, encoded.data)
            _settle_file(parent.fd, output.name, revision)
            parent.verify_root()
        budget.hash(len(encoded.data))
        print(str(output), hashlib.sha256(encoded.data).hexdigest(), len(encoded.data))
    finally:
        charge = encoded.charge
        encoded = None
        budget.release(charge)
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
