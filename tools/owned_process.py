"""Owned process groups, cancellation and settlement for qualification tools."""
import os
import signal
import subprocess
import threading
import time

class ProcessScope:
    """Request cancellation; each executing thread owns settlement of its group."""
    def __init__(self):
        self.cancelled = threading.Event()
        self.lock = threading.Lock()
        self.children = {}

    def add(self, process):
        with self.lock:
            self.children[process.pid] = process

    def remove(self, process):
        with self.lock:
            self.children.pop(process.pid, None)

    def cancel(self):
        # Signal handlers must not wait or acquire a lock interrupted on this thread.
        self.cancelled.set()


def _signal_owned_group(process, number):
    try:
        os.killpg(process.pid, number)
        return True
    except ProcessLookupError:
        return False
    except PermissionError as error:
        # Darwin can report EPERM for a just-exited group. An owned child that
        # is still running is a real signalling failure and must be reported.
        try:
            process.wait(timeout=0.1)
        except subprocess.TimeoutExpired:
            raise error
        return False


def _settle_owned_group(process, grace=0.2):
    """One owner sends TERM/KILL, including after leader exit, and reaps its child."""
    errors = []
    try:
        present = _signal_owned_group(process, signal.SIGTERM)
    except OSError as error:
        errors.append(error)
        present = True
    deadline = time.monotonic() + grace
    while present and time.monotonic() < deadline:
        process.poll()  # Reap the leader without mistaking it for the whole group.
        try:
            present = _signal_owned_group(process, 0)
        except OSError as error:
            errors.append(error)
            break
        if present:
            time.sleep(0.005)
    if present:
        try:
            _signal_owned_group(process, signal.SIGKILL)
        except OSError as error:
            errors.append(error)
    # A group-level failure must not skip the independently owned direct child.
    if errors and process.poll() is None:
        try:
            process.kill()
        except ProcessLookupError:
            pass
        except OSError as error:
            errors.append(error)
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired as error:
        errors.append(error)
    if errors:
        raise errors[0]


def execute_process(command, log, root, env, timeout, scope=None):
    with log.open('xb') as stream:
        process = subprocess.Popen(command, cwd=root, env=env, stdout=stream,
                                   stderr=subprocess.STDOUT, start_new_session=True)
        interrupted = False
        try:
            # Registration belongs inside the protected lifetime as well.
            if scope is not None:
                scope.add(process)
            deadline = time.monotonic() + timeout
            while True:
                interrupted = scope is not None and scope.cancelled.is_set()
                remaining = deadline - time.monotonic()
                if interrupted or remaining <= 0:
                    interrupted = True
                    break
                try:
                    process.wait(timeout=min(0.05, remaining))
                    break
                except subprocess.TimeoutExpired:
                    continue
        except KeyboardInterrupt:
            interrupted = True
        finally:
            try:
                _settle_owned_group(process)
            finally:
                if scope is not None:
                    scope.remove(process)
        return process.returncode, interrupted or (scope is not None and scope.cancelled.is_set())
