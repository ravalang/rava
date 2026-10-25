"""Measured process execution and source-bound evidence utilities."""
import hashlib
import json
import os
from pathlib import Path
import platform
import signal
import subprocess
import sys
import threading
import time

LOG_LIMIT = 1024 * 1024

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
    logging_failed = threading.Event()
    logging_errors = {}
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
        try:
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
        except Exception as error:
            with lock:
                logging_errors[name] = str(error) or type(error).__name__
            logging_failed.set()

    def logging_error():
        with lock:
            return 'process log I/O failed: ' + '; '.join(
                f'{name}: {error}' for name, error in sorted(logging_errors.items()))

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
            if time.monotonic() >= deadline or overflow.is_set() or logging_failed.is_set():
                failure = (logging_error() if logging_failed.is_set() else
                           'process log limit exceeded' if overflow.is_set() else 'process timeout')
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
        if logging_failed.is_set():
            failure = logging_error()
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
    try:
        save(log_dir / 'process.json', record)
    except OSError as error:
        record.update(status='failed', retention_error=str(error))
        record.setdefault('error', 'process result could not be retained')
        raise ProcessFailure(record) from error
    if record['status'] != 'passed':
        raise ProcessFailure(record)
    return record, bytes(buffers['stdout']), bytes(buffers['stderr'])
