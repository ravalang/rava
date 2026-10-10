"""Bounded cleared-environment probes with one owner of process settlement."""
from __future__ import annotations
from dataclasses import dataclass
import os
import selectors
import subprocess
import time
from m06_campaign import _settle_owned_group
from .bounds import Budget, CaptureError
from .inventory import MAX_PATH

MAX_OUTPUT = 1024 * 1024
READ_BLOCK = 64 * 1024


@dataclass(frozen=True)
class Result:
    arguments: tuple[str, ...]
    environment: tuple[tuple[str, str], ...]
    cwd: str
    exit_code: int
    failure: str | None
    elapsed_ms: int
    stdout: bytes
    stderr: bytes

    def require_success(self):
        if self.failure is not None or self.exit_code != 0:
            raise CaptureError(f"native probe failed: {self.failure or 'exit status'} ({self.exit_code})")
        return self


def _text(value):
    if not isinstance(value, str) or "\0" in value:
        raise CaptureError("native probe arguments require NUL-free text")
    try:
        size = len(value.encode("utf-8"))
    except UnicodeEncodeError as error:
        raise CaptureError("native probe arguments require UTF-8") from error
    if size > MAX_PATH:
        raise CaptureError("native probe argument exceeds its byte bound")
    return size


class Probes:
    def __init__(self, budget=None):
        self.budget = budget or Budget()
        self.results = []
        self.evidence_bytes = 0

    def run(self, arguments, environment, timeout=30.0, maximum=MAX_OUTPUT):
        if not 0 < timeout <= 600 or not 0 < maximum <= MAX_OUTPUT:
            raise CaptureError("native probe needs a bounded timeout and output allowance")
        if not 1 <= len(arguments) <= 4096 or not 0 <= len(environment) <= 64:
            raise CaptureError("native probe argument or environment count exceeded")
        _text(arguments[0])
        if not os.path.isabs(arguments[0]):
            raise CaptureError("native probe executable must be explicitly selected")
        amount = 1024 + sum(64 + 6 * _text(value) for value in arguments)
        for name, value in environment.items():
            if not name or "=" in name:
                raise CaptureError("native probe environment name is invalid")
            amount += 128 + 6 * (_text(name) + _text(value))
        if self.evidence_bytes + maximum > self.budget.limits.evidence:
            raise CaptureError("native probe evidence allowance exceeded")
        self.budget.record(amount)
        # Two fixed output arenas plus the final returned bytes coexist at copy
        # time. Read blocks and selector/pipe records are covered independently.
        scratch = 3 * maximum + READ_BLOCK + 4096
        retained_output = 0
        try:
            with self.budget.scratch(scratch):
                argv = tuple(arguments)
                env = tuple(sorted(environment.items()))
                result = self._execute(argv, env, timeout, maximum)
                output = len(result.stdout) + len(result.stderr)
                self.budget.reserve(output)
                retained_output = output
                self.results.append(result)
                self.evidence_bytes += output
                return result
        except BaseException:
            self.budget.release(amount + retained_output)
            self.budget.records -= 1
            raise

    def _execute(self, argv, environment, timeout, maximum):
        stdout = bytearray(maximum)
        stderr = bytearray(maximum)
        counts = [0, 0]
        failure = None
        started = time.monotonic()
        deadline = started + timeout
        selector = selectors.DefaultSelector()
        try:
            process = subprocess.Popen(argv, cwd="/", env=dict(environment), stdin=subprocess.DEVNULL,
                                       stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                       start_new_session=True, bufsize=0)
        except BaseException:
            selector.close()
            raise
        try:
            for index, stream in enumerate((process.stdout, process.stderr)):
                os.set_blocking(stream.fileno(), False)
                selector.register(stream, selectors.EVENT_READ, index)
            while selector.get_map() or process.poll() is None:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    failure = "timeout"
                    break
                if not selector.get_map():
                    try:
                        process.wait(timeout=min(remaining, 0.05))
                    except subprocess.TimeoutExpired:
                        continue
                    break
                for key, _ in selector.select(min(remaining, 0.05)):
                    try:
                        block = os.read(key.fd, READ_BLOCK)
                    except BlockingIOError:
                        continue
                    if not block:
                        selector.unregister(key.fileobj)
                        continue
                    index = key.data
                    target = stdout if index == 0 else stderr
                    available = maximum - sum(counts)
                    copied = min(available, len(block))
                    target[counts[index]:counts[index] + copied] = memoryview(block)[:copied]
                    counts[index] += copied
                    if copied != len(block):
                        failure = "output limit"
                        break
                if failure is not None:
                    break
        finally:
            try:
                _settle_owned_group(process)
            finally:
                selector.close()
                process.stdout.close()
                process.stderr.close()
        return Result(argv, environment, "/", process.returncode, failure,
                      int((time.monotonic() - started) * 1000),
                      bytes(memoryview(stdout)[:counts[0]]), bytes(memoryview(stderr)[:counts[1]]))
