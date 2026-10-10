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
from complete_programs import PURE

LOG_LIMIT = 1024 * 1024
STORAGE_LIMIT = 64 * 1024 * 1024
WARMUPS, SAMPLES = 2, 9
CORPUS = [
    ('answer', 'examples/native/answer.rava', '42\n'),
    ('tail-sum', 'examples/native/tail-sum.rava', '5000050000\n'),
    ('record-counter', 'examples/native/record-counter.rava', '50005000\n'),
] + [(name, f'examples/complete/{name}.rava', expected) for name, expected in PURE.items()]


def sha(path):
    hasher = hashlib.sha256()
    with Path(path).open('rb') as source:
        while chunk := source.read(1024 * 1024):
            hasher.update(chunk)
    return hasher.hexdigest()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def save(path, record):
    temp = path.with_suffix('.tmp')
    # OS argument spellings may contain surrogate-escaped bytes. ASCII JSON
    # preserves them reversibly while keeping the retained file valid UTF-8.
    temp.write_text(json.dumps(record, indent=2, ensure_ascii=True) + '\n')
    temp.replace(path)


def clean_env():
    names = ['PATH', 'HOME', 'LANG', 'LC_ALL', 'TMPDIR', 'RUSTUP_HOME', 'CARGO_HOME',
             'RAVA_CLANG', 'SDKROOT', 'CARGO_TARGET_DIR']
    env = {name: os.environ[name] for name in names if name in os.environ}
    env.update(CARGO_NET_OFFLINE='true', CARGO_BUILD_JOBS='4', CARGO_INCREMENTAL='0',
               PYTHONDONTWRITEBYTECODE='1')
    return env


def text_command(command, root, env):
    result = subprocess.run(command, cwd=root, env=env, capture_output=True, text=True, timeout=60)
    if result.returncode:
        raise ValueError(f'{command}: {result.stderr[-2000:]}')
    return result.stdout


def source_identity(root, manifest=None):
    if manifest:
        record = json.loads(Path(manifest).read_text())
        files = record['files']
        for name, expected in files.items():
            path = root / name
            if not path.resolve().is_relative_to(root.resolve()) or sha(path) != expected:
                raise ValueError(f'source identity changed: {name}')
    else:
        repository = Path(text_command(['git', 'rev-parse', '--show-toplevel'], root, clean_env()).strip()).resolve()
        if root.resolve() != repository:
            raise ValueError('qualification workspace must be the repository root')
        if not (root / 'Cargo.toml').is_file():
            raise ValueError('qualification workspace must contain Cargo.toml')
        if text_command(['git', 'status', '--porcelain'], root, clean_env()).strip():
            raise ValueError('benchmark qualification requires clean committed source')
        names = text_command(['git', 'ls-files', '-z'], root, clean_env()).split('\0')
        files = {name: sha(root / name) for name in names if name}
        record = {'commit': text_command(['git', 'rev-parse', 'HEAD'], root, clean_env()).strip()}
    return {'commit': record['commit'], 'clean': True, 'files': files,
            'manifest_sha256': digest(json.dumps(files, sort_keys=True).encode())}


class ProcessFailure(RuntimeError):
    def __init__(self, record):
        self.record = record
        super().__init__(record.get('error', f"process exited {record.get('exit_code')}"))


def run_process(command, cwd, env, log_dir, timeout=180, log_limit=LOG_LIMIT, stdin_path=None):
    """Drain bounded pipes while wait4 retains this child's own resource record."""
    log_dir.mkdir(parents=True, exist_ok=False)
    record = {'command': [str(x) for x in command], 'log': str(log_dir), 'status': 'running'}
    started = time.perf_counter_ns()
    overflow = threading.Event()
    lock = threading.Lock()
    remaining = [log_limit]
    buffers = {'stdout': bytearray(), 'stderr': bytearray()}
    process = None
    input_stream = None
    readers = []
    finished = threading.Event()
    waited = {}

    def kill_group():
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        except PermissionError:
            # Darwin may report EPERM once a concurrently reaped group is gone.
            if not finished.wait(.05):
                os.kill(process.pid, signal.SIGKILL)

    def drain(stream, name):
        with stream, (log_dir / f'{name}.log').open('wb') as log:
            while chunk := stream.read1(4096):
                with lock:
                    kept = chunk[:remaining[0]]
                    remaining[0] -= len(kept)
                    if len(kept) < len(chunk):
                        overflow.set()
                buffers[name].extend(kept)
                log.write(kept)
                log.flush()

    try:
        if platform.system() not in ('Darwin', 'Linux') or not hasattr(os, 'wait4'):
            raise ValueError('process memory measurements require macOS or Linux wait4')
        input_stream = Path(stdin_path).open('rb') if stdin_path else None
        process = subprocess.Popen(record['command'], cwd=cwd, env=env, stdout=subprocess.PIPE,
                                   stderr=subprocess.PIPE, stdin=input_stream or subprocess.DEVNULL,
                                   start_new_session=True)
        for name, stream in [('stdout', process.stdout), ('stderr', process.stderr)]:
            reader = threading.Thread(target=drain, args=(stream, name), daemon=True)
            reader.start()
            readers.append(reader)
        def reap():
            try:
                _, status, usage = os.wait4(process.pid, 0)
                waited.update(status=status, usage=usage, elapsed_ns=time.perf_counter_ns()-started)
            except BaseException as error:
                waited['error'] = str(error)
            finally:
                finished.set()

        waiter = threading.Thread(target=reap, daemon=True)
        waiter.start()
        deadline = time.monotonic() + timeout
        failure = None
        while not finished.wait(.002):
            if time.monotonic() >= deadline or overflow.is_set():
                failure = 'process timeout' if not overflow.is_set() else 'process log limit exceeded'
                kill_group()
                finished.wait(5)
                break
        if not finished.is_set() or 'error' in waited:
            raise ValueError(waited.get('error', 'process did not settle'))
        status, usage = waited['status'], waited['usage']
        process.returncode = os.waitstatus_to_exitcode(status)
        record['elapsed_ns'] = waited['elapsed_ns']
        for reader in readers:
            reader.join(timeout=2)
        if any(reader.is_alive() for reader in readers):
            kill_group()
            for reader in readers:
                reader.join(timeout=2)
            failure = 'descendant retained process output pipes'
        rss = int(usage.ru_maxrss) * (1 if platform.system() == 'Darwin' else 1024)
        record.update(exit_code=process.returncode, peak_rss_bytes=rss,
                      user_cpu_ns=round(usage.ru_utime * 1_000_000_000),
                      system_cpu_ns=round(usage.ru_stime * 1_000_000_000),
                      memory_method='wait4 ru_maxrss; child process and waited-for descendants',
                      stdout_sha256=digest(buffers['stdout']))
        if overflow.is_set():
            failure = 'process log limit exceeded'
        if rss <= 0:
            failure = 'missing process peak memory measurement'
        if failure or process.returncode:
            raise ValueError(failure or f'process exited {process.returncode}')
        record['status'] = 'passed'
    except BaseException as error:
        if process is not None and process.returncode is None:
            try:
                kill_group()
                if 'waiter' in locals():
                    finished.wait(5)
                    if 'status' in waited:
                        process.returncode = os.waitstatus_to_exitcode(waited['status'])
                else:
                    _, status, _ = os.wait4(process.pid, 0)
                    process.returncode = os.waitstatus_to_exitcode(status)
            except (ProcessLookupError, ChildProcessError, PermissionError):
                pass
        for reader in readers:
            reader.join(timeout=2)
        record.update(status='failed', error=str(error) or type(error).__name__)
    if input_stream is not None: input_stream.close()
    save(log_dir / 'process.json', record)
    if record['status'] != 'passed':
        raise ProcessFailure(record)
    return record, bytes(buffers['stdout']), bytes(buffers['stderr'])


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
