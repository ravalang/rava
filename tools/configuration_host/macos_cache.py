"""Pinned Apple shared-cache family and the selected active-cache OS boundary."""
from contextlib import contextmanager
import ctypes
import os
import stat
import struct
import sys
import uuid
from .bounds import CaptureError
from .inventory import MAX_PATH, path, revision
from .linux_paths import captured_bytes

DIRECTORY = 'System/Volumes/Preboot/Cryptexes/OS/System/Library/dyld'
BASE = 'dyld_shared_cache_arm64e'
SUFFIXES = ('', '.dylddata', '.dyldreadonly', '.dyldlinkedit')
QUERY_COUNT = 399


def family_name(name):
    if name in (BASE, BASE + '.atlas', BASE + '.map'):
        return True
    if not name.startswith(BASE + '.'):
        return False
    tail = name[len(BASE) + 1:]
    return (len(tail) >= 2 and tail[:2].isascii() and tail[:2].isdigit()
            and 1 <= int(tail[:2]) <= 99 and tail[2:] in SUFFIXES)


def query_names():
    yield BASE
    for index in range(1, 100):
        for suffix in sorted(SUFFIXES):
            yield f'{BASE}.{index:02}{suffix}'
    yield BASE + '.atlas'
    yield BASE + '.map'


def header_uuid(raw, file_length):
    if len(raw) < 104 or raw[:16] != b'dyld_v1  arm64e\0':
        raise CaptureError('shared cache requires the selected bounded arm64e header')
    offset, count = struct.unpack_from('<II', raw, 16)
    if not 104 <= offset <= 1024 * 1024 or not 1 <= count <= 4096 or offset + 32 * count > file_length:
        raise CaptureError('shared cache mapping header exceeds its captured file')
    value = uuid.UUID(bytes=raw[88:104])
    if value.int == 0:
        raise CaptureError('shared cache UUID is absent')
    return str(value).upper()


class ActiveCache:
    """Apple signatures: bool(uint8_t[16]) and bool(const char *)."""
    def __init__(self):
        if sys.platform != 'darwin':
            raise CaptureError('active Apple shared cache requires macOS')
        system = ctypes.CDLL(None)
        try:
            self._uuid = system._dyld_get_shared_cache_uuid
            self._contains = system._dyld_shared_cache_contains_path
            self._canonical = system._dyld_shared_cache_real_path
        except AttributeError as error:
            raise CaptureError('selected macOS shared-cache interfaces are unavailable') from error
        self._uuid.argtypes = [ctypes.POINTER(ctypes.c_ubyte)]
        self._uuid.restype = ctypes.c_bool
        self._contains.argtypes = [ctypes.c_char_p]
        self._contains.restype = ctypes.c_bool
        self._canonical.argtypes = [ctypes.c_char_p]
        self._canonical.restype = ctypes.c_void_p

    def identity(self):
        buffer = (ctypes.c_ubyte * 16)()
        if not self._uuid(buffer):
            raise CaptureError('the process has no active shared cache')
        return str(uuid.UUID(bytes=bytes(buffer))).upper()

    def contains(self, value):
        if not isinstance(value, str) or not value.startswith('/') or '\0' in value:
            raise CaptureError('shared-cache membership requires an absolute path')
        try:
            raw = value.encode('utf-8')
        except UnicodeEncodeError as error:
            raise CaptureError('shared-cache member path requires UTF-8') from error
        if len(raw) > MAX_PATH:
            raise CaptureError('shared-cache member path exceeds its bound')
        return self._contains(raw)

    def canonical(self, value):
        if not isinstance(value, str) or len(value) > MAX_PATH or not value.startswith('/') or '\0' in value:
            raise CaptureError('shared-cache canonical lookup requires a bounded absolute path')
        try:
            raw = value.encode('utf-8')
        except UnicodeEncodeError as error:
            raise CaptureError('shared-cache member path requires UTF-8') from error
        if len(raw) > MAX_PATH:
            raise CaptureError('shared-cache member path exceeds its bound')
        pointer = self._canonical(raw)
        if not pointer:
            return None
        # The OS owns the returned C string. Bound its read before creating the
        # Python string; CacheFamily admits this fixed buffer around the call.
        result = bytearray(MAX_PATH + 1)
        source = ctypes.cast(pointer, ctypes.POINTER(ctypes.c_ubyte))
        for index in range(MAX_PATH + 1):
            value = source[index]
            if value == 0:
                try:
                    text = bytes(result[:index]).decode('utf-8')
                except UnicodeDecodeError as error:
                    raise CaptureError('shared-cache canonical name requires UTF-8') from error
                if not text.startswith('/') or any(ord(c) < 32 for c in text):
                    raise CaptureError('shared-cache canonical name requires an absolute path')
                path(text[1:])
                return text
            result[index] = value
        raise CaptureError('shared-cache canonical name exceeds its bound')


class CacheFamily:
    """One complete namespace observation supplies all exact-file query rows."""
    def __init__(self, root, active):
        self.root, self.budget, self.active = root, root.budget, active
        self.directory = DIRECTORY
        self.budget.record(1024)
        self._directory_identity = None
        self._directory_revision = None
        self._searches = None
        self.identity = active.identity()
        with self._scan() as (observed, scanned_revision):
            if BASE not in observed:
                raise CaptureError('selected shared cache base file is absent')
            amount = 256 + sum(128 + 6 * len(name.encode()) for name in observed)
            self.budget.reserve(amount)
            self.members = tuple(sorted(observed))
            for name in self.members:
                value = self.directory + '/' + name
                row = root.capture_file(value)
                if root._file_bindings[row['path']] != observed[name]:
                    raise CaptureError('shared cache changed between observation and capture')
            base = self.directory + '/' + BASE
            with captured_bytes(root, base, 104, prefix=True) as raw:
                disk = header_uuid(raw, root.files[base]['length'])
            if disk != self.identity or active.identity() != self.identity:
                raise CaptureError('active shared cache UUID differs from selected cache files')
            del observed
        self._directory_revision = scanned_revision

    @contextmanager
    def _scan(self, reuse=False):
        # Every possible member fits this fixed arena; unrelated entries only
        # incur bounded namespace work while the directory stream advances.
        with self.budget.scratch(4096 + QUERY_COUNT * (256 + 6 * 255)):
            descriptor = self.root._parent(self.directory.split('/'))
            members = None
            try:
                before = os.fstat(descriptor)
                identity = (before.st_dev, before.st_ino)
                if self._directory_identity is None:
                    self._directory_identity = identity
                elif identity != self._directory_identity:
                    raise CaptureError('shared cache directory identity changed')
                members = {}
                if reuse and revision(before) == self._directory_revision:
                    for name in self.members:
                        self.budget.compare(len(name.encode()))
                        try:
                            value = os.stat(name, dir_fd=descriptor, follow_symlinks=False)
                        except OSError as error:
                            raise CaptureError('shared cache member revision changed') from error
                        if not stat.S_ISREG(value.st_mode):
                            raise CaptureError('shared cache family members require regular files')
                        members[name] = revision(value)
                else:
                    with os.scandir(descriptor) as entries:
                        for entry in entries:
                            try:
                                name_length = len(entry.name.encode())
                            except UnicodeEncodeError as error:
                                raise CaptureError('shared cache names require UTF-8') from error
                            self.budget.compare(64 + name_length)
                            if not entry.name.startswith(BASE):
                                continue
                            if not family_name(entry.name):
                                raise CaptureError('shared cache family has an unsupported member name')
                            value = entry.stat(follow_symlinks=False)
                            if not stat.S_ISREG(value.st_mode):
                                raise CaptureError('shared cache family members require regular files')
                            members[entry.name] = revision(value)
                if revision(os.fstat(descriptor)) != revision(before):
                    raise CaptureError('shared cache directory changed during observation')
                yield members, revision(before)
                reopened = self.root._parent(self.directory.split('/'))
                try:
                    current = os.fstat(reopened)
                    if revision(current) != revision(before):
                        raise CaptureError('shared cache directory pathname changed')
                finally:
                    os.close(reopened)
            finally:
                members = None
                os.close(descriptor)

    def verify(self):
        self.root.verify_root()
        if self.active.identity() != self.identity:
            raise CaptureError('active shared cache changed')
        with self._scan(reuse=True) as (observed, scanned_revision):
            if len(observed) != len(self.members) or any(name not in observed for name in self.members):
                raise CaptureError('shared cache family membership changed')
            for name in self.members:
                if observed[name] != self.root._file_bindings[self.directory + '/' + name]:
                    raise CaptureError('shared cache member revision changed')
            del observed
        if self.active.identity() != self.identity:
            raise CaptureError('active shared cache changed during observation')
        self.root.verify_root()
        self._directory_revision = scanned_revision

    def membership(self, name):
        """Join one logical lookup between the caller's complete family checks."""
        if self.active.identity() != self.identity:
            raise CaptureError('active shared cache changed before membership lookup')
        result = self.active.contains(name)
        if self.active.identity() != self.identity:
            raise CaptureError('active shared cache changed during membership lookup')
        return result

    def canonical(self, name):
        with self.budget.scratch(8 * MAX_PATH + 512):
            if self.active.identity() != self.identity:
                raise CaptureError('active shared cache changed before canonical lookup')
            present = self.active.contains(name)
            result = self.active.canonical(name)
            if present != (result is not None):
                raise CaptureError('shared-cache membership and canonical name disagree')
            if result is not None:
                if not isinstance(result, str) or not result.startswith('/') or any(ord(c) < 32 for c in result):
                    raise CaptureError('shared-cache canonical name requires an absolute path')
                path(result[1:])
                if not self.active.contains(result) or self.active.canonical(result) != result:
                    raise CaptureError('shared-cache canonical name is not stable')
            if self.active.identity() != self.identity:
                raise CaptureError('active shared cache changed during canonical lookup')
            return result

    def contains(self, name):
        self.verify()
        result = self.membership(name)
        self.verify()
        return result

    def searches(self):
        self.verify()
        if self._searches is None:
            self.budget.reserve(64 + 16 * QUERY_COUNT)
            rows = []
            for name in query_names():
                path(name)
                amount = 768 + 12 * (len(self.directory.encode()) + len(name.encode()) + 1)
                self.budget.record(amount)
                candidates = [self.directory + '/' + name] if name in self.members else []
                rows.append({'directory': self.directory, 'query': {'file': name}, 'candidates': candidates})
            self._searches = tuple(rows)
        return self._searches
