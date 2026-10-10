#!/usr/bin/env python3
"""Qualify the current source on macOS arm64 in one command (Design 109).

Runs the incremental gate, then the native release and profiles, pack review with the 14
controlled cases and catalog publication, the shared Rust readback, the public CLI campaign and
the scenario joins, and writes QUALIFICATION.json. Every step after the gate goes through
gate_native: a finished step with the same key is reused in place, not run again.
"""
from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tools'))
import gate_native  # noqa: E402
from gate import (DEFAULT_STORE, STORE_VARIABLE, digest_files, foreign_python, key_environment,  # noqa: E402
                  narrow, python_closure, sha_file, tracked_files)

SCHEMA = 'rava.macos-qualification'
IDENTITY = 'ravalang'
# RAVA_MACOS_STEPS points tests at stand-in step programs.
STEPS = Path(os.environ.get('RAVA_MACOS_STEPS') or ROOT / 'tools' / 'macos_qualification')
PROGRAMS = {name: STEPS / (name + '.py') for name in
            ('produce', 'prepare_review', 'pending_cases', 'publish', 'readback_build', 'public_cli',
             'adapters', 'bind_gate_logs')}
READER = STEPS / 'catalog_readback.rs'


def fresh(base, name):
    """The first absent `<name>-NN` folder; step programs create their outputs exactly once."""
    for index in range(1, 1000):
        path = base / f'{name}-{index:02d}'
        if not path.exists():
            return path
    raise SystemExit('no free output folder for ' + name)


def read_json(path):
    return json.loads(Path(path).read_text())


def check(command, **kwargs):
    result = subprocess.run([str(part) for part in command], **kwargs)
    if result.returncode:
        raise SystemExit(f'step command failed ({result.returncode}): {command[1] if len(command) > 1 else command}')
    return result


def review_step(native, output, coordinator, reviewer, python=sys.executable):
    """Approved rows, the pack review record, the 14 controlled cases and publication."""
    execution = read_json(native / 'execution.json')
    if execution.get('status') != 'pending-review' or len(execution.get('profiles', [])) != 2:
        raise SystemExit('native execution has not produced its two pending packs')
    output.mkdir(mode=0o700)
    rows = [{'target': row['target'], 'profile': row['profile'],
             'pending': {'file': row['pending'], 'digest': row['digest'], 'length': row['length']},
             'maintainer': coordinator, 'reviewer': reviewer} for row in execution['profiles']]
    (output / 'approved-rows.json').write_text(json.dumps(rows, indent=2) + '\n')
    for name in ('review', 'store'):
        (output / name).mkdir(mode=0o700)
    check([python, '-B', PROGRAMS['prepare_review'], '--workspace', ROOT, '--attempt', native,
           '--approved-rows', output / 'approved-rows.json', '--coordinator', coordinator,
           '--output', output / 'review/accepted.json', '--macos-publication', output / 'publication',
           '--macos-store', output / 'store', '--profile', 'release'])
    check([python, '-B', PROGRAMS['pending_cases'], '--workspace', ROOT, '--review',
           output / 'review/accepted.json', '--output', output / 'cases'])
    if read_json(output / 'cases/result.json').get('status') != 'passed':
        raise SystemExit('controlled cases did not pass')
    with (output / 'publication.json').open('x') as stream:
        check([python, '-B', PROGRAMS['publish'], '--workspace', ROOT, '--review',
               output / 'review/accepted.json', '--view', 'macos'], stdout=stream)


class Pipeline:
    def __init__(self, plan, output, coordinator, reviewer, inventories=(), full=False, env=None):
        if not coordinator or not reviewer:
            raise SystemExit('supply the --coordinator and --reviewer identities')
        self.plan_template = plan
        self.out = Path(output).resolve()
        self.coordinator, self.reviewer = coordinator, reviewer
        self.inventories = [Path(path) for path in inventories]
        self.full = full
        self.env = dict(os.environ if env is None else env)
        self.store = Path(self.env.get(STORE_VARIABLE) or DEFAULT_STORE)
        self.python = sys.executable
        self.steps = []
        self.commit = subprocess.run(['git', 'rev-parse', 'HEAD'], cwd=ROOT, capture_output=True,
                                     text=True).stdout.strip()

    # Inputs -----------------------------------------------------------------------------
    def prepare(self):
        if subprocess.run(['git', 'status', '--porcelain'], cwd=ROOT, capture_output=True, text=True).stdout:
            raise SystemExit('qualification requires a clean committed tree')
        self.out.mkdir(parents=True, exist_ok=True)
        self.files = tracked_files(ROOT)
        manifest = self.out / 'source.json'
        timestamp = int(subprocess.run(['git', 'log', '-1', '--format=%ct'], cwd=ROOT, capture_output=True,
                                       text=True).stdout.strip())
        manifest.write_text(json.dumps({'commit': self.commit, 'timestamp': timestamp, 'files': self.files},
                                       indent=2) + '\n')
        self.manifest = manifest
        plan = json.loads(json.dumps(self.plan_template))
        plan.update(workspace=str(ROOT), source_manifest=str(manifest), output=str(self.out / 'unused'))
        self.plan_path = self.out / 'plan.json'
        self.plan_path.write_text(json.dumps(plan, indent=1) + '\n')
        self.plan = plan
        mac = plan['macos']
        self.target = Path(mac['target_directory'])
        build = mac.get('build_environment', {})
        for name in ('SDKROOT', 'RAVA_TREE_SITTER'):
            if name in build:
                self.env.setdefault(name, build[name])
        self.env.setdefault('RAVA_CLANG', str(Path(mac['native']['tool']) / mac['native']['entries']['cc']))
        self.environment = key_environment(self.env)

    def digest(self, entry=None, roots=()):
        """Tracked inputs minus the global exclusions, Python outside `entry`'s closure and `roots`."""
        closure = python_closure(ROOT, ROOT / entry, self.files) if entry else None
        narrowing = narrow(self.files, set(), roots=roots)
        return digest_files(self.files, lambda name: narrowing.include(name) and not (
            closure is not None and foreign_python(name, closure)))[0]

    # Steps ------------------------------------------------------------------------------
    def record(self, name, status, folder, receipt, key, seconds=None):
        self.steps.append({'name': name, 'status': status, 'folder': str(folder), 'key': key,
                           'receipt': {'path': str(receipt), 'sha256': sha_file(receipt)} if Path(receipt).is_file()
                           else None, 'seconds': seconds})
        print(f'qualify-macos: {name} {status} ({folder})', flush=True)

    def attempt(self, name, material, prefix, receipt, command, accept):
        """Run or reuse one step; return its status, folder, key and wall time without recording it."""
        output = fresh(self.out, prefix)
        started = time.monotonic()
        status, folder, key = gate_native.run_or_reuse(self.store, name, material, output, receipt,
                                                       command(output), self.commit, accept, self.full,
                                                       env=self.env)
        return status, Path(folder), key, round(time.monotonic() - started, 1)

    def step(self, name, material, prefix, receipt, command, accept):
        status, folder, key, seconds = self.attempt(name, material, prefix, receipt, command, accept)
        self.record(name, status, folder, folder / receipt, key, seconds)
        if status == 'failed':
            raise SystemExit(f'{name} failed; see {folder}')
        return folder

    def together(self, steps):
        """Run independent steps at the same time and record them in the order given (Design 109, amendment 2).

        Each step is `(name, material, prefix, receipt, command, accept)`. Every step finishes, so a passed step is
        stored for reuse even when another fails; the run then fails naming each failed step.
        """
        with ThreadPoolExecutor(max_workers=len(steps)) as pool:
            futures = [pool.submit(self.attempt, *spec) for spec in steps]
            results = [future.result() for future in futures]
        failed = []
        for (name, _, _, receipt, _, _), (status, folder, key, seconds) in zip(steps, results):
            self.record(name, status, folder, folder / receipt, key, seconds)
            if status == 'failed':
                failed.append(f'{name} (see {folder})')
        if failed:
            raise SystemExit('failed: ' + ', '.join(failed))

    def gate(self):
        output = fresh(self.out, 'gate')
        command = [self.python, '-B', ROOT / 'tools/qualify_stdlib.py', '--workspace', ROOT, '--source-manifest',
                   self.manifest, '--report-dir', output, '--target-dir', self.target, '--timeout', '7200']
        if self.full:
            command.append('--full')
        started = time.monotonic()
        result = subprocess.run([str(part) for part in command], env=self.env)
        run = output / 'run.json'
        status = read_json(run).get('status') if run.is_file() else 'failed'
        self.record('gate', 'ran' if result.returncode == 0 and status == 'passed' else 'failed', output, run, None,
                    round(time.monotonic() - started, 1))
        if self.steps[-1]['status'] == 'failed':
            raise SystemExit('gate failed; see ' + str(output))
        return run

    def after_gate(self, gate_run):
        # The review step requires HEAD and every source file to match the native attempt's manifest,
        # so a native attempt is reused only for its own commit (Design 109).
        native = self.step('native', {
            'commit': self.commit,
            'source': self.digest('tools/macos_qualification/produce.py'), 'environment': self.environment,
            'native': gate_native.native_identity(self.plan), 'macos': self.plan['macos']},
            'native', 'execution.json',
            lambda output: [self.python, '-B', PROGRAMS['produce'], '--workspace', ROOT, '--plan', self.plan_path,
                            '--output', output],
            lambda receipt: read_json(receipt).get('status') == 'pending-review')
        programs = {name: self.digest('tools/macos_qualification/' + name + '.py')
                    for name in ('prepare_review', 'pending_cases', 'publish')}
        review = self.step('review', {
            'native': sha_file(native / 'execution.json'), 'identities': [self.coordinator, self.reviewer],
            'programs': programs}, 'review', 'publication.json',
            lambda output: [self.python, '-B', __file__, '_review', '--native', native, '--output', output,
                            '--coordinator', self.coordinator, '--reviewer', self.reviewer],
            lambda receipt: read_json(receipt).get('status') == 'published-awaiting-readback')
        publication = read_json(review / 'publication.json')
        selection = review / 'publication/host-selection.json'
        self.step('readback', {
            'catalog': publication['catalog'], 'reader': sha_file(READER),
            'builder': sha_file(PROGRAMS['readback_build']), 'selection': sha_file(selection),
            'source': self.digest(roots=('tools/',)), 'environment': self.environment},
            'readback', 'result.json',
            lambda output: [self.python, '-B', PROGRAMS['readback_build'], '--workspace', ROOT, '--source-manifest',
                            self.manifest, '--target-directory', self.target, '--environment',
                            native / 'macos/build-environment.json', '--source', READER,
                            '--reviewed-source-sha256', sha_file(READER), '--selection', selection,
                            '--output', output],
            lambda receipt: read_json(receipt).get('status') == 'passed')
        release = next((native / 'macos/extracted').glob('rava-*-aarch64-apple-darwin'))
        archive = next((native / 'macos/release').glob('rava-*.tar.gz'))
        # The two campaigns read the review's publication and nothing of each other, so they run at the same
        # time (Design 109, amendment 2). Design 111: the adapter campaign needs this publication's catalog
        # and this Mac's tools, so it starts after the review step.
        self.together([
            ('public-cli', {
                'compiler': sha_file(release / 'bin/rava'), 'archive': sha_file(archive),
                'selection': sha_file(selection), 'runner': sha_file(PROGRAMS['public_cli']),
                'environment': self.environment},
             'public-cli', 'report.json',
             lambda output: [self.python, '-B', PROGRAMS['public_cli'], '--workspace', ROOT, '--rava',
                             release / 'bin/rava', '--standard', release / 'share/rava/stdlib', '--toolchain',
                             selection, '--output', output, '--commit', self.commit],
             lambda receipt: (lambda value: value.get('status') == 'passed' and value.get('command_count') == 34
                              and value.get('case_count') == 11)(read_json(receipt))),
            ('adapters', {
                'source': self.digest(), 'catalog': publication['catalog'], 'selection': sha_file(selection),
                'runner': sha_file(PROGRAMS['adapters']), 'environment': self.environment},
             'adapters', 'result.json',
             lambda output: [self.python, '-B', PROGRAMS['adapters'], '--workspace', ROOT, '--publication',
                             review / 'publication', '--target-directory', self.target, '--output', output],
             lambda receipt: read_json(receipt).get('status') == 'passed'),
        ])
        self.joins(gate_run)

    def joins(self, gate_run):
        """Bind each scenario inventory's tests to the gate log; always run, they take seconds."""
        if not self.inventories:
            return
        folder = fresh(self.out, 'joins')
        folder.mkdir()
        raw = self.manifest.read_bytes()
        for inventory in self.inventories:
            value = read_json(inventory)
            value['source_commit'] = self.commit
            value['full_source_manifest'] = {**value.get('full_source_manifest', {}), 'path': str(self.manifest),
                                             'sha256': hashlib.sha256(raw).hexdigest(), 'files': len(self.files)}
            for item in value['test_inventory']:
                item['source_sha256'] = self.files[item['source_path']]
            bound = folder / inventory.name
            bound.write_text(json.dumps(value, indent=2) + '\n')
            result = folder / (inventory.stem + '-JOIN.json')
            subprocess.run([self.python, '-B', str(PROGRAMS['bind_gate_logs']), '--join', str(bound), '--macos-run',
                            str(gate_run), '--linux-run', str(gate_run), '--output', str(result)])
            macos = read_json(result)['platforms']['macos']
            self.record('join:' + inventory.stem, 'ran' if macos.get('status') == 'gate-tests-bound' else 'failed',
                        folder, result, None)
            if self.steps[-1]['status'] == 'failed':
                raise SystemExit('scenario join failed: ' + str(macos.get('error')))

    def write(self, status):
        value = {'schema': SCHEMA, 'version': 1, 'status': status, 'source_commit': self.commit,
                 'source_manifest': {'path': str(self.manifest), 'sha256': sha_file(self.manifest)},
                 'full': self.full, 'recorded_at': datetime.now(timezone.utc).isoformat(), 'steps': self.steps}
        (self.out / 'QUALIFICATION.json').write_text(json.dumps(value, indent=2) + '\n')

    def run(self):
        self.prepare()
        try:
            self.after_gate(self.gate())
        except SystemExit:
            self.write('failed')
            raise
        self.write('passed')
        return 0


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if argv[:1] == ['_review']:
        parser = argparse.ArgumentParser()
        for name in ('native', 'output', 'coordinator', 'reviewer'):
            parser.add_argument('--' + name, required=True)
        args = parser.parse_args(argv[1:])
        review_step(Path(args.native), Path(args.output), args.coordinator, args.reviewer)
        return 0
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--plan', type=Path, required=True, help='machine plan: target directory and native tools')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--coordinator', default=IDENTITY)
    parser.add_argument('--reviewer', default=IDENTITY)
    parser.add_argument('--inventory', type=Path, action='append', default=[])
    parser.add_argument('--full', action='store_true', help='rerun every step, ignoring stored results')
    args = parser.parse_args(argv)
    return Pipeline(read_json(args.plan), args.output, args.coordinator, args.reviewer, args.inventory,
                    args.full).run()


if __name__ == '__main__':
    raise SystemExit(main())
