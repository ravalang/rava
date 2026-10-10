#!/usr/bin/env python3
"""Bounded scheduled fuzzing, Miri and dependency-advisory qualification."""
from __future__ import annotations
import argparse
import json
import os
from pathlib import Path
import shutil
from benchmark import clean_env, run_process, save, sha

ROOT = Path(__file__).resolve().parent.parent
PINS = json.loads((ROOT / 'tools/verification_tools.json').read_text())


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('campaign', choices=('fuzz', 'miri', 'audit'))
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--seconds', type=int, default=60)
    p.add_argument('--runs', type=int, default=10000)
    p.add_argument('--seed', type=int, default=20260923)
    p.add_argument('--toolchain', default=PINS['nightly'])
    p.add_argument('--advisory-db', type=Path, default=ROOT / 'target/verification-tools/advisory-db')
    a = p.parse_args()
    if not 1 <= a.seconds <= 3600 or not 1 <= a.runs <= 10000000:
        p.error('campaign bounds are outside the supported range')
    out = a.output.resolve(); out.mkdir(parents=True, exist_ok=False)
    env = clean_env()
    env['PATH'] = str(ROOT / 'target/verification-tools/analysis/bin') + os.pathsep + env['PATH']
    env['CARGO_NET_OFFLINE'] = 'true'
    env['CARGO_BUILD_JOBS'] = '2'
    report = {'campaign': a.campaign, 'status': 'running', 'seed': a.seed, 'steps': [], 'pins': PINS}

    def run(name, command, timeout=1800):
        record, stdout, stderr = run_process(command, ROOT, env, out / name, timeout=timeout)
        report['steps'].append({'name': name, **record})
        save(out / 'report.json', report)
        return stdout, stderr

    try:
        locks = [ROOT / 'Cargo.lock', ROOT / 'editors/zed-rava/Cargo.lock', ROOT / 'fuzz/Cargo.lock']
        lock_hashes = {str(path.relative_to(ROOT)): sha(path) for path in locks}
        report['lockfiles'] = lock_hashes
        if a.campaign in ('fuzz', 'miri'):
            rust, _ = run('toolchain', ['rustc', '+' + a.toolchain, '-vV'])
            if PINS['nightly_commit'] not in rust.decode():
                raise ValueError('analysis toolchain differs from the pinned nightly')
            run('fuzz-format', ['cargo', 'fmt', '--manifest-path', 'fuzz/Cargo.toml', '--', '--check'])
            run('locked-fuzz-workspace', ['cargo', 'metadata', '--manifest-path', 'fuzz/Cargo.toml',
                '--no-deps', '--offline', '--locked', '--format-version', '1'])
        if a.campaign == 'fuzz':
            version, _ = run('version', ['cargo-fuzz', '--version'])
            if version.decode().strip() != 'cargo-fuzz ' + PINS['cargo_fuzz']['version']:
                raise ValueError('cargo-fuzz version differs from the pin')
            for target in ('source', 'parser', 'formatter', 'core'):
                corpus = out / target / 'corpus'; corpus.mkdir(parents=True)
                artifacts = out / target / 'artifacts'; artifacts.mkdir()
                if target == 'core':
                    (corpus / 'valid').write_bytes(b''.join(bytes((0, i + 1, 0, i)) for i in range(32)) + b'\0')
                else:
                    for source in sorted((ROOT / 'docs/spec/v0.1/examples').glob('*.rava')):
                        if source.stat().st_size <= 8192:
                            shutil.copyfile(source, corpus / source.name)
                    (corpus / 'partial').write_bytes(b'def main() ret Int =\n  return 1 times\n')
                    (corpus / 'unicode').write_bytes(b'\xff\x00\r\n')
                    if target == 'source':
                        wire = {'version': 2, 'sources': [{'name': 'a.rava', 'file_id': 1, 'revision': 0,
                            'hash': '0' * 64, 'bytes': 1}], 'operations': ['literal'],
                            'sites': [[[0, 0, 1, 1, 1, 1, 1, 1, 2, 2, 2, 0], [1, 'x', 0, 1, 0, 0], None]]}
                        (corpus / 'native-table').write_text(json.dumps(wire))
                for fixture in sorted((ROOT / 'fuzz/regressions' / target).glob('*')):
                    if fixture.is_file():
                        shutil.copyfile(fixture, corpus / ('regression-' + fixture.name))
                run(target + '-run', ['cargo', '+' + a.toolchain, 'fuzz', 'run', target, str(corpus),
                    '--codegen-units', '16', '--', f'-max_total_time={a.seconds}', f'-runs={a.runs}',
                    f'-seed={a.seed}', '-timeout=10', '-rss_limit_mb=2048', '-max_len=8192',
                    '-artifact_prefix=' + str(artifacts) + '/'], timeout=2400 + a.seconds)
        elif a.campaign == 'miri':
            run('setup', ['cargo', '+' + a.toolchain, 'miri', 'setup'])
            for crate, test in [('rava-runtime', 'tests::exact_arithmetic'),
                                ('rava-runtime', 'tests::expired_handles'),
                                ('rava-runtime', 'tests::return_keeps_ancestor_values'),
                                ('rava-runtime', 'number_tests::exact_decimal_identity'),
                                ('rava-runtime', 'number_tests::kinds_and_denominator_are_checked'),
                                ('rava-core', 'tests::')]:
                run(crate + '-' + test.replace(':', '_'), ['cargo', '+' + a.toolchain, 'miri', 'test',
                    '-p', crate, '--lib', '--offline', '--locked', test])
        else:
            version, _ = run('version', ['cargo-audit', '--version'])
            if version.decode().strip() != 'cargo-audit ' + PINS['cargo_audit']['version']:
                raise ValueError('cargo-audit version differs from the pin')
            database = a.advisory_db.resolve()
            revision, _ = run('database', ['git', '-C', str(database), 'rev-parse', 'HEAD'])
            report['database'] = {'revision': revision.decode().strip(), 'path': str(database),
                'bytes': sum(p.stat().st_size for p in database.rglob('*') if p.is_file())}
            for name, path in [('root', ROOT / 'Cargo.lock'), ('editor', ROOT / 'editors/zed-rava/Cargo.lock'),
                               ('fuzz', ROOT / 'fuzz/Cargo.lock')]:
                report[name + '_lock_sha256'] = sha(path)
                run(name, ['cargo', 'audit', '--no-fetch', '--db', str(database), '--file', str(path), '--json'])
        if {str(path.relative_to(ROOT)): sha(path) for path in locks} != lock_hashes:
            raise ValueError('analysis changed a qualified lockfile')
        report['status'] = 'passed'
    except (Exception, KeyboardInterrupt) as error:
        report['status'] = 'failed'
        report['error'] = str(error) or type(error).__name__
        report['failed_process'] = getattr(error, 'record', None)
    finally:
        save(out / 'report.json', report)
    print(json.dumps({'status': report['status'], 'report': str(out / 'report.json')}), flush=True)
    return 0 if report['status'] == 'passed' else 1


if __name__ == '__main__':
    raise SystemExit(main())
