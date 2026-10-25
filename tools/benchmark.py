"""Measure committed Rava sources with the release toolchain; retain every sample."""
from __future__ import annotations
import argparse
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import signal
import statistics
import subprocess
import sys
import threading
import time
from native_cases import PURE

LOG_LIMIT = 1024 * 1024
STORAGE_LIMIT = 64 * 1024 * 1024
WARMUPS, SAMPLES = 2, 9
CORPUS = [
    ('answer', 'examples/native/answer.rava', '42\n'),
    ('tail-sum', 'examples/native/tail-sum.rava', '5000050000\n'),
    ('record-counter', 'examples/native/record-counter.rava', '50005000\n'),
] + [(name, f'examples/complete/{name}.rava', expected) for name, expected in PURE.items()]


from process_measurement import (sha, digest, save, clean_env, text_command,
                                 source_identity, ProcessFailure, run_process)


def summarize(samples):
    if not samples:
        raise ValueError('no performance samples')
    values = []
    for row in samples:
        if row['iterations'] < 1 or row['elapsed_ns'] <= 0 or row['peak_rss_bytes'] <= 0:
            raise ValueError('missing or invalid measurement')
        values.append(row['elapsed_ns'] // row['iterations'])
    median = int(statistics.median(values))
    return dict(median_ns=median, min_ns=min(values), max_ns=max(values),
                mad_ns=int(statistics.median(abs(value - median) for value in values)))


def require_output(observed, expected):
    if observed != expected.encode():
        raise ValueError(f'output mismatch: expected {expected!r}, observed {observed[:1000]!r}')


def retained_size(output):
    return sum(path.stat().st_size for path in output.rglob('*')
               if path.is_file() and 'binaries' not in path.relative_to(output).parts)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--workspace', type=Path, default=Path(__file__).resolve().parent.parent)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--source-manifest', type=Path)
    a = parser.parse_args(argv)
    root, out = a.workspace.resolve(), a.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    env = clean_env()
    record = {'schema_version': 1, 'status': 'running', 'started_at': datetime.now(timezone.utc).isoformat(),
              'cases': [], 'failures': []}
    save(out / 'report.json', record)
    current_case, current_phase = 'setup', 'source'
    try:
        identity = source_identity(root, a.source_manifest)
        save(out / 'source.json', identity)
        record['source'] = {k: v for k, v in identity.items() if k != 'files'}
        record['environment'] = {'os': platform.platform(), 'architecture': platform.machine(),
                                 'cpu': platform.processor() or platform.machine(), 'load_average': list(os.getloadavg()), 'python': platform.python_version(),
                                 'rust': text_command(['rustc', '-Vv'], root, env),
                                 'clang': text_command([env.get('RAVA_CLANG', 'clang'), '--version'], root, env),
                                 'limits': 'unchanged Rava defaults; no inherited runtime overrides'}
        record['plan'] = {'warmups': WARMUPS, 'samples': SAMPLES, 'native_flags': None,
                          'corpus_sha256': digest(json.dumps(CORPUS).encode()),
                          'timeouts': {'build': 1200, 'process': 180, 'campaign': 1800}}
        current_phase = 'toolchain-build'
        build, _, _ = run_process(['cargo', 'build', '--workspace', '--release', '--frozen'],
                                  root, env, out / 'build', timeout=1200)
        record['toolchain_build'] = build
        metadata = json.loads(text_command(['cargo', 'metadata', '--no-deps', '--format-version', '1', '--frozen'], root, env))
        artifacts = Path(metadata['target_directory']) / 'release'
        compiler, runtime, worker = (artifacts / name for name in ['rava', 'librava_runtime.a', 'xtask'])
        env['RAVA_RUNTIME_LIB'] = str(runtime)
        record['artifacts'] = {name: {'path': str(path), 'sha256': sha(path),
                                     'bytes': path.stat().st_size, 'profile': 'release'}
                               for name, path in [('compiler', compiler), ('runtime', runtime), ('worker', worker)]}
        binaries = out / 'binaries'
        binaries.mkdir()
        deadline = time.monotonic() + 1800

        def invoke(command, log):
            left = deadline - time.monotonic()
            if left <= 0:
                raise ValueError('measurement campaign timeout')
            if retained_size(out) >= STORAGE_LIMIT - LOG_LIMIT:
                raise ValueError('retained data limit exceeded')
            return run_process(command, root, env, log, timeout=min(180, left))

        for name, relative, expected in CORPUS:
            current_case = name
            source = root / relative
            case = {'id': name, 'source_sha256': sha(source), 'source_bytes': source.stat().st_size,
                    'expected_stdout_sha256': digest(expected.encode()), 'phases': []}
            record['cases'].append(case)
            current_phase = 'reference'
            ref, stdout, stderr = invoke([compiler, 'reference', source, '--json'], out / name / 'reference')
            reference = json.loads(stdout)
            if not reference.get('success') or stderr:
                raise ValueError('reference execution failed')
            require_output(reference['output'].encode(), expected)
            case['reference_statistics'] = reference['statistics']
            case['reference_process'] = ref
            executable = binaries / name
            for phase in ['parse', 'check', 'emit', 'native-build', 'execute']:
                current_phase = phase
                row = {'name': phase, 'samples': [], 'warmups': []}
                case['phases'].append(row)
                count = 1
                if phase in ('parse', 'check', 'emit'):
                    calibration, raw, err = invoke([worker, 'bench-worker', phase, source, '1'], out / name / phase / 'calibration')
                    data = json.loads(raw)
                    if err or data['elapsed_ns'] <= 0:
                        raise ValueError('invalid phase calibration')
                    count = min(1000, max(1, math.ceil(100_000_000 / data['elapsed_ns'])))
                    row['calibration'] = {**calibration, 'worker': data}
                for index in range(WARMUPS + SAMPLES):
                    if phase in ('parse', 'check', 'emit'):
                        command = [worker, 'bench-worker', phase, source, str(count)]
                    elif phase == 'native-build':
                        if executable.exists():
                            executable.unlink()
                        command = [compiler, 'build', source, '-o', executable, '--json']
                    else:
                        command = [executable]
                    sample, stdout, stderr = invoke(command, out / name / phase / str(index))
                    sample['iterations'] = count
                    if stderr:
                        raise ValueError('unexpected stderr during measurement')
                    if phase in ('parse', 'check', 'emit'):
                        data = json.loads(stdout)
                        if data.get('phase') != phase or data.get('iterations') != count:
                            raise ValueError('phase measurement identity mismatch')
                        sample['process_elapsed_ns'] = sample['elapsed_ns']
                        sample['elapsed_ns'] = data['elapsed_ns']
                    elif phase == 'execute':
                        require_output(stdout, expected)
                    else:
                        built = json.loads(stdout)
                        flags = [built['native_optimization']]
                        if not built['success'] or flags not in (['-O0'], ['-O2']):
                            raise ValueError('invalid native build identity')
                        if record['plan']['native_flags'] not in (None, flags):
                            raise ValueError('native optimization changed during measurement')
                        record['plan']['native_flags'] = flags
                    row['warmups' if index < WARMUPS else 'samples'].append(sample)
                    save(out / 'report.json', record)
                row.update(summarize(row['samples']))
                if phase == 'parse':
                    row['source_bytes_per_second'] = case['source_bytes'] * 1_000_000_000 // row['median_ns']
                print(f'{name}: {phase} median {row["median_ns"] / 1e6:.3f} ms', flush=True)
            executable.unlink()
        if source_identity(root, a.source_manifest) != identity:
            raise ValueError('source identity changed during measurement')
        for item in record['artifacts'].values():
            if sha(item['path']) != item['sha256']:
                raise ValueError('artifact changed during measurement')
        if retained_size(out) >= STORAGE_LIMIT:
            raise ValueError('retained data limit exceeded')
        record['status'] = 'passed'
    except (Exception, KeyboardInterrupt) as error:
        record['status'] = 'failed'
        record['failures'].append({'case': current_case, 'phase': current_phase,
                                   'reason': str(error) or type(error).__name__,
                                   'process': getattr(error, 'record', None)})
    finally:
        binaries = out / 'binaries'
        if binaries.is_dir():
            for path in binaries.iterdir():
                if path.is_file():
                    path.unlink()
        record['finished_at'] = datetime.now(timezone.utc).isoformat()
        save(out / 'report.json', record)
    print(json.dumps({'status': record['status'], 'report': str(out / 'report.json'),
                      'failures': record['failures']}, indent=2), flush=True)
    return 0 if record['status'] == 'passed' else 1


if __name__ == '__main__':
    raise SystemExit(main())
