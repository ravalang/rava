"""Pinned execution journals, bounded JSON and scoped process cancellation."""
from contextlib import contextmanager
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import signal
import stat

from configuration_catalog import _json
from .bounds import CaptureError
from .catalog_publication import _same_directory, _settle_file, _write, absolute
from .inventory import DIR_FLAGS, FILE_FLAGS, MAX_PATH, Root, path, revision
from .probe import Probes

JOURNAL_BYTES = 256 * 1024


def text(value):
    if type(value) is not str or len(value) > MAX_PATH:
        raise CaptureError('execution text exceeds its scalar bound')
    try:
        size = len(value.encode('utf-8'))
    except UnicodeEncodeError as error:
        raise CaptureError('execution text requires UTF-8') from error
    if size > MAX_PATH or '\0' in value:
        raise CaptureError('execution text exceeds its byte bound or contains NUL')
    return value


def location(value):
    return absolute(text(value))


def read_json(filename, maximum, budget):
    """Return original bytes and decoded ownership in the caller's arena."""
    filename = Path(location(os.fspath(filename)))
    descriptor = os.open(filename, FILE_FLAGS)
    try:
        before = os.fstat(descriptor)
        if not stat.S_ISREG(before.st_mode) or not 0 < before.st_size <= maximum:
            raise CaptureError('execution JSON file exceeds its byte bound')
        # Immutable bytes, mutable read buffer and decoded containers overlap.
        budget.reserve(4096 + 66 * before.st_size)
        with os.fdopen(os.dup(descriptor), 'rb') as stream:
            raw = stream.read(before.st_size + 1)
        if len(raw) != before.st_size or revision(os.fstat(descriptor)) != revision(before):
            raise CaptureError('execution JSON changed while reading')
        reopened = os.stat(filename, follow_symlinks=False)
        if revision(reopened) != revision(before):
            raise CaptureError('execution JSON pathname changed while reading')
        try:
            value = _json(raw)
        except (ValueError, RecursionError, UnicodeError) as error:
            raise CaptureError('execution JSON is malformed') from error
        return raw, value
    finally:
        os.close(descriptor)


def _json_bound(value, maximum):
    """Measure a journal tree before JSON encoding, including signed exits."""
    count = peak = 0
    def visit(item, depth, sorting=0):
        nonlocal count, peak
        peak = max(peak, 4096 + 512 * depth + sorting)
        count += 1
        if count > 65_536 or depth > 32:
            raise CaptureError('execution record structure exceeds its bound')
        if item is None or type(item) is bool:
            return 5
        if type(item) is int and -(1 << 63) <= item < (1 << 64):
            return 21
        if type(item) is str:
            text(item)
            size = 2 + 12 * len(item)
            peak = max(peak, 4096 + 512 * depth + sorting + 2 * size)
            return size
        if type(item) in (list, tuple):
            if len(item) > 65_536:
                raise CaptureError('execution record rows exceed their bound')
            size = 2
            for child in item:
                size += 1 + visit(child, depth + 1, sorting)
                if size > maximum:
                    raise CaptureError('execution record exceeds its byte bound')
            return size
        if type(item) is dict:
            if len(item) > 65_536:
                raise CaptureError('execution record rows exceed their bound')
            size = 2
            sorting += 96 * len(item)
            peak = max(peak, 4096 + 512 * depth + sorting)
            for key, child in item.items():
                if type(key) is not str:
                    raise CaptureError('execution record key requires text')
                size += 2 + visit(key, depth + 1, sorting) + visit(child, depth + 1, sorting)
                if size > maximum:
                    raise CaptureError('execution record exceeds its byte bound')
            return size
        raise CaptureError('execution record value is unsupported')
    amount = visit(value, 0) + 1
    if amount > maximum:
        raise CaptureError('execution record exceeds its byte bound')
    return amount, peak


class Directory:
    """Own a pinned create-only child and its parent for an execution scope."""
    def __init__(self, destination, budget):
        location(os.fspath(destination))
        self.budget = budget
        budget.reserve(4096 + 16 * MAX_PATH)
        self.name = path(Path(destination).name)
        self.parent = Root(Path(destination).parent, budget)
        self.fd = None
        try:
            self.parent.verify_root()
            os.mkdir(self.name, 0o700, dir_fd=self.parent.fd)
            self.fd = os.open(self.name, DIR_FLAGS, dir_fd=self.parent.fd)
            self.path = Path(self.parent.canonical) / self.name
            self.verify()
        except BaseException:
            self.close()
            raise

    def verify(self):
        _same_directory(self.parent.fd, self.name, self.fd)
        self.parent.verify_root()

    def write(self, name, data):
        if '/' in path(name):
            raise CaptureError('execution output requires one filename')
        self.verify()
        expected = _write(self.fd, name, data)
        _settle_file(self.fd, name, expected)
        self.verify()

    def json(self, name, value, maximum=1024*1024, *, reserved=False):
        if '/' in path(name):
            raise CaptureError('execution output requires one filename')
        amount, workspace = _json_bound(value, maximum)
        charge = 2 * amount + workspace
        if reserved and workspace > JOURNAL_BYTES:
            raise CaptureError('execution journal workspace exceeds its reservation')
        if reserved:
            # Each encoder chunk contains at most one bounded string. Retained
            # argument tuples are borrowed; total record size needs no arena.
            self.verify()
            descriptor = os.open(name, os.O_WRONLY | os.O_CREAT | os.O_EXCL |
                                 os.O_NOFOLLOW | os.O_CLOEXEC, 0o644, dir_fd=self.fd)
            sha, length = hashlib.sha256(), 0
            try:
                encoder = json.JSONEncoder(ensure_ascii=True, sort_keys=True,
                                           separators=(',', ':'))
                for chunk in encoder.iterencode(value):
                    encoded = chunk.encode('ascii')
                    length += len(encoded)
                    if length >= maximum:
                        raise CaptureError('execution journal record exceeds its bound')
                    sha.update(encoded)
                    offset = 0
                    while offset < len(encoded):
                        count = os.write(descriptor, memoryview(encoded)[offset:])
                        if count <= 0:
                            raise CaptureError('execution journal write made no progress')
                        offset += count
                    del encoded, chunk
                if os.write(descriptor, b'\n') != 1:
                    raise CaptureError('execution journal newline write failed')
                sha.update(b'\n'); length += 1
                expected = revision(os.fstat(descriptor))
            finally:
                os.close(descriptor)
            _settle_file(self.fd, name, expected)
            self.verify()
            return {'sha256': sha.hexdigest(), 'bytes': length}
        with self.budget.scratch(charge):
            encoded = (json.dumps(value, ensure_ascii=True, sort_keys=True,
                                  separators=(',', ':')) + '\n').encode('ascii')
            self.write(name, encoded)
            result = {'sha256': hashlib.sha256(encoded).hexdigest(), 'bytes': len(encoded)}
            del encoded
            return result

    def close(self):
        if self.fd is not None:
            os.close(self.fd)
            self.fd = None
        self.parent.close()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()


def counters(budget):
    return {key: getattr(budget, key) for key in
            ('retained', 'peak', 'records', 'record_peak', 'hashed', 'compared')}


def failure(error):
    # Bounded slicing precedes UTF-8 encoding; exception constructors are bounded
    # at our own boundaries, while external errors are trimmed for the journal.
    description = str(error)[:4096]
    encoded = description.encode('utf-8', 'replace')[:4096]
    return {'class': type(error).__name__[:256],
            'description': encoded.decode('utf-8', 'ignore')}


class Journal:
    def __init__(self, directory):
        self.directory = directory
        self.budget = directory.budget
        self.budget.reserve(JOURNAL_BYTES)
        self.sequence = 0
        self.phase = 'created'
        self.descriptor = os.open('progress.jsonl', os.O_WRONLY | os.O_CREAT | os.O_EXCL |
                                  os.O_NOFOLLOW | os.O_CLOEXEC, 0o644, dir_fd=directory.fd)
        self.progress_revision = revision(os.fstat(self.descriptor))

    def progress(self, phase, platform, profile=None, status='passed'):
        if self.sequence >= 128:
            raise CaptureError('execution progress record count exceeded')
        for item in (phase, platform, status):
            text(item)
        if profile is not None:
            text(profile)
        row = {'sequence':self.sequence, 'platform':platform, 'profile':profile,
               'phase':phase, 'status':status, 'time':datetime.now(timezone.utc).isoformat()}
        amount, workspace = _json_bound(row, 8192)
        if 2 * amount + workspace > JOURNAL_BYTES:
            raise CaptureError('execution progress workspace exceeded')
        self.directory.verify()
        _settle_file(self.directory.fd, 'progress.jsonl', self.progress_revision)
        encoded = (json.dumps(row, ensure_ascii=True, separators=(',', ':')) + '\n').encode('ascii')
        offset = 0
        while offset < len(encoded):
            count = os.write(self.descriptor, memoryview(encoded)[offset:])
            if count <= 0:
                raise CaptureError('execution progress write made no progress')
            offset += count
        self.progress_revision = revision(os.fstat(self.descriptor))
        _settle_file(self.directory.fd, 'progress.jsonl', self.progress_revision)
        self.sequence += 1
        self.phase = phase

    def failed(self, error, platform, profile=None):
        self.directory.json('failure.json', {'phase':self.phase, 'platform':platform,
            'profile':profile, 'error':failure(error), 'budget':counters(self.budget)},
            maximum=32*1024, reserved=True)

    def close(self):
        if self.descriptor is not None:
            os.close(self.descriptor)
            self.descriptor = None


class JournalProbes(Probes):
    def __init__(self, budget, directory):
        super().__init__(budget)
        if directory.budget is not budget:
            raise CaptureError('probe journal requires the capture ledger')
        self.directory = directory
        self.index = 0

    def run(self, *arguments, **keywords):
        result = super().run(*arguments, **keywords)
        # The result remains charged by Probes. Stream its original buffers;
        # fixed metadata encoding uses Journal's pre-admitted workspace.
        if self.index >= 65_536:
            raise CaptureError('execution probe journal count exceeded')
        name = f'probe-{self.index:05d}'
        self.directory.write(name + '.stdout', result.stdout)
        self.directory.write(name + '.stderr', result.stderr)
        self.directory.json(name + '.json', {'arguments':result.arguments,
            'environment':result.environment, 'cwd':result.cwd, 'exit_code':result.exit_code,
            'failure':result.failure, 'elapsed_ms':result.elapsed_ms,
            'stdout':{'bytes':len(result.stdout), 'sha256':hashlib.sha256(result.stdout).hexdigest()},
            'stderr':{'bytes':len(result.stderr), 'sha256':hashlib.sha256(result.stderr).hexdigest()}},
            maximum=32*1024*1024, reserved=True)
        self.index += 1
        return result


class Interrupted(BaseException):
    """Unwind direct release/probe owners before recording cancellation."""


@contextmanager
def timed(seconds):
    if not 0 < seconds <= 21_600:
        raise CaptureError('execution scope requires a bounded deadline')
    handlers = {}
    previous_timer = signal.getitimer(signal.ITIMER_REAL)
    if previous_timer != (0.0, 0.0):
        raise CaptureError('execution deadline requires an unowned process timer')
    def interrupt(number, _frame):
        raise Interrupted('deadline' if number == signal.SIGALRM else signal.Signals(number).name)
    try:
        for number in (signal.SIGINT, signal.SIGTERM, signal.SIGALRM):
            handlers[number] = signal.signal(number, interrupt)
        signal.setitimer(signal.ITIMER_REAL, seconds)
        yield
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        for number, handler in handlers.items():
            signal.signal(number, handler)


@contextmanager
def cancellable():
    """Keep cancellation on the owner stack between individually timed phases."""
    handlers={}
    def interrupt(number,_frame):
        raise Interrupted(signal.Signals(number).name)
    try:
        for number in (signal.SIGINT,signal.SIGTERM):
            handlers[number]=signal.signal(number,interrupt)
        yield
    finally:
        for number,handler in handlers.items():signal.signal(number,handler)
