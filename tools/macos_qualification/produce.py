#!/usr/bin/env python3
"""Run the macOS platform execution and retain its two pending packs (Design 109)."""
import argparse
import hashlib
import os
from pathlib import Path
import sys

# Raised controller and profile working limits; evidence stays 16 MiB.
PROFILE_LIMITS = {'metadata': 256 * 1024 * 1024, 'records': 262_144,
                  'hash_work': 64 * 1024 * 1024 * 1024, 'namespace_work': 256 * 1024 * 1024}
SCHEMA = 'rava.macos-host-qualification-execution-result'


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('workspace', 'plan', 'output'):
        parser.add_argument('--' + name, required=True)
    args = parser.parse_args(argv)
    workspace = Path(args.workspace).resolve(strict=True)
    sys.path.insert(0, str(workspace / 'tools'))
    from configuration_host.bounds import Budget, CaptureError, Limits
    import configuration_host.execution_platform as execution_platform
    execution_platform.Budget = lambda limits=None: Budget(limits or Limits(**PROFILE_LIMITS))
    from configuration_host.execution import completed_rows, source_module, verify_result
    from configuration_host.execution_io import Directory, Journal, cancellable, failure, location, read_json
    from configuration_host.execution_plan import MACOS, PROFILES, manifest, validate
    from configuration_host.execution_platform import checked_source, file_identity, run_platform

    def require(condition, detail):
        if not condition:
            raise CaptureError(detail)

    budget = Budget(Limits(**PROFILE_LIMITS))
    budget.reserve(128 * 1024)
    plan_filename = Path(location(args.plan))
    plan_raw, plan = read_json(plan_filename, 64 * 1024, budget)
    validate(plan)
    require(plan['workspace'] == str(workspace), 'plan workspace differs from selected frozen modules')
    source_module(workspace)
    require(sys.platform == 'darwin' and os.uname().machine == 'arm64',
            'macOS-only execution requires the selected macOS arm64 host')
    source_raw, source = read_json(plan['source_manifest'], 1024 * 1024, budget)
    manifest(source)
    budget.hash(len(plan_raw) + len(source_raw))
    plan_sha = hashlib.sha256(plan_raw).hexdigest()
    COMMIT = source['commit']
    SOURCE_SHA256 = hashlib.sha256(source_raw).hexdigest()
    checked_source(workspace, plan['source_manifest'], source, source_raw, budget)

    output = Path(location(args.output))
    require(not output.exists() and not output.is_symlink(), 'execution requires an absent output')
    parent = output.parent.resolve(strict=True)
    require(parent.is_dir(), 'execution output parent must be a directory')
    output = parent / output.name
    mac = plan['macos']
    selected_inputs = [workspace, Path(mac['target_directory']), plan_filename,
                       Path(plan['source_manifest']), Path(mac['native']['sysroot']),
                       Path(mac['native']['resource'])]
    selected_inputs.extend(Path(mac['native']['tool']) / entry
                           for entry in mac['native']['entries'].values())
    for selected in selected_inputs:
        selected = selected.resolve(strict=True)
        require(output != selected and not output.is_relative_to(selected)
                and not selected.is_relative_to(output), 'execution output overlaps a macOS input')

    def controls_check():
        require(file_identity(plan_filename, budget, 64 * 1024)
                == {'sha256': plan_sha, 'bytes': len(plan_raw)}, 'original execution plan changed')
        checked_source(workspace, plan['source_manifest'], source, source_raw, budget)

    with cancellable(), Directory(output, budget) as directory:
        journal = Journal(directory)
        result = {'schema': SCHEMA, 'version': 1, 'scope': 'macos-only',
                  'source_commit': COMMIT, 'status': 'failed',
                  'plan': {'file': str(plan_filename), 'digest': plan_sha, 'length': len(plan_raw)},
                  'source_manifest': {'file': plan['source_manifest'], 'digest': SOURCE_SHA256,
                                      'length': len(source_raw)}, 'platforms': [], 'profiles': []}
        try:
            directory.write('plan.json', plan_raw)
            directory.write('source.json', source_raw)
            directory.json('producer.json', {'file': str(Path(__file__).resolve()),
                **file_identity(Path(__file__).resolve(), budget, 64 * 1024),
                'operation': 'configuration_host.execution_platform.run_platform',
                'target': MACOS, 'profiles': list(PROFILES)})
            controls_check()
            journal.progress('macos', MACOS, status='running')
            value = run_platform(workspace, plan['source_manifest'], source, source_raw,
                                 mac, MACOS, directory.path / 'macos', budget)
            checked = verify_result(value, MACOS, COMMIT, directory.path / 'macos', budget)
            result['platforms'] = [checked]
            result['profiles'] = checked['profiles']
            controls_check()
            directory.verify()
            result['status'] = 'pending-review'
            journal.progress('two-macos-pending-packs', MACOS)
        except BaseException as error:
            result['failure'] = {'phase': journal.phase, 'error': failure(error)}
            journal.failed(error, MACOS)
            try:
                result['profiles'] = completed_rows(directory.path, budget)
                require(all(row['target'] == MACOS for row in result['profiles']),
                        'partial execution contains a foreign platform row')
            except Exception as receipt_error:
                result['partial_receipt_error'] = failure(receipt_error)
        finally:
            directory.json('execution.json', result)
            journal.close()
        return 0 if result['status'] == 'pending-review' else 1


if __name__ == '__main__':
    raise SystemExit(main())
