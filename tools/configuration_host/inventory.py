"""Pinned regular files, explicit flattened aliases and sealed search namespaces."""
from __future__ import annotations
import hashlib
from bisect import bisect_left
import os
from pathlib import Path
import stat
from .bounds import Budget, CaptureError

CHUNK = 64 * 1024
MAX_PATH = 4096
MAX_PARTS = 128
MAX_LINKS = 64
MAX_ABSENCE_PARENTS = 128
DIR_FLAGS = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC
FILE_FLAGS = os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC | os.O_NONBLOCK


def revision(value):
    return (value.st_dev, value.st_ino, value.st_mode, value.st_nlink,
            value.st_size, value.st_mtime_ns, value.st_ctime_ns)


def path(value, empty=False):
    if not isinstance(value, str):
        raise CaptureError("inventory path must be text")
    try:
        length = len(value.encode("utf-8"))
    except UnicodeEncodeError as error:
        raise CaptureError("inventory paths require UTF-8") from error
    if empty and not value:
        return value
    if (not value or length > MAX_PATH or "\\" in value or "\0" in value
            or any(part in ("", ".", "..") for part in value.split("/"))
            or len(value.split("/")) > MAX_PARTS):
        raise CaptureError("inventory path must be bounded and relative")
    return value


def _literal_directory(absolute):
    absolute = os.fspath(absolute)
    if not absolute.startswith("/"):
        raise CaptureError("selected root must be absolute")
    descriptor = os.open("/", DIR_FLAGS)
    try:
        for part in absolute.split("/")[1:]:
            if not part:
                continue
            path(part)
            child = os.open(part, DIR_FLAGS, dir_fd=descriptor)
            os.close(descriptor)
            descriptor = child
        return descriptor
    except BaseException:
        os.close(descriptor)
        raise


class Root:
    """An explicit selected alias is bound once to an independently pinned root."""
    def __init__(self, selected, budget=None):
        self.budget = budget or Budget()
        self.selected = os.path.abspath(os.fspath(selected))
        self.canonical = str(Path(self.selected).resolve(strict=True))
        if len(self.selected.encode()) > MAX_PATH or len(self.canonical.encode()) > MAX_PATH:
            raise CaptureError("selected root path exceeds its bound")
        self.budget.reserve(512 + 6 * (len(self.selected.encode()) + len(self.canonical.encode())))
        self.fd = _literal_directory(self.canonical)
        self.root_identity = os.fstat(self.fd)
        self.files = {}
        self.aliases = {}
        self.searches = {}
        self._file_bindings = {}
        self._alias_bindings = {}
        self._directory_bindings = {}
        self._absence_parents = {}
        self._absent_directories = {}
        try:
            self.verify_root()
        except BaseException:
            self.close()
            raise

    def close(self):
        for descriptor, _ in self._absence_parents.values():
            os.close(descriptor)
        self._absence_parents.clear()
        if self.fd is not None:
            os.close(self.fd)
            self.fd = None

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def verify_root(self):
        # Child creation changes directory timestamps, while its identity remains
        # the selected capability. Individual files and aliases keep full revisions.
        expected = (self.root_identity.st_dev, self.root_identity.st_ino)
        for selected in (self.selected, self.canonical):
            current = os.stat(selected)
            if not stat.S_ISDIR(current.st_mode) or (current.st_dev, current.st_ino) != expected:
                raise CaptureError("selected native root changed")

    def _parent(self, parts):
        descriptor = os.dup(self.fd)
        try:
            for part in parts:
                child = os.open(part, DIR_FLAGS, dir_fd=descriptor)
                os.close(descriptor)
                descriptor = child
            return descriptor
        except BaseException:
            os.close(descriptor)
            raise

    def _retain_alias(self, name, target, kind, raw, identity):
        previous = self.aliases.get(name)
        if previous is not None:
            if previous["target"] != target or previous["kind"] != kind or self._alias_bindings[name] != (raw, identity):
                raise CaptureError("native alias changed between observations")
            return
        self.budget.record(768 + 6 * (len(name.encode()) + len(target.encode()) + len(raw.encode())))
        self.aliases[name] = {"path": name, "target": target, "kind": kind}
        self._alias_bindings[name] = (raw, identity)

    def resolve(self, name, allow_missing=False):
        # Share the physical component-order resolver with loader/link inputs.
        # Its import is local because it also uses this module's file constants.
        from .linux_paths import resolve_absolute
        path(name)
        with self.budget.scratch(8 * MAX_PATH + 256):
            absolute = self.canonical.rstrip("/") + "/" + name
            return resolve_absolute(self, absolute, allow_missing=allow_missing)

    def capture_file(self, name, observer=None):
        canonical, kind = self.resolve(name)
        if kind != "file":
            raise CaptureError("native input requires a regular file")
        if canonical in self.files:
            self._verify_file(canonical, False)
            return self.files[canonical]
        self.budget.record(768 + 6 * len(canonical.encode()))
        row, binding = self._read_file(canonical, observer)
        self.files[canonical] = row
        self._file_bindings[canonical] = binding
        return row

    def _read_file(self, name, observer=None):
        parts = path(name).split("/")
        parent = self._parent(parts[:-1])
        descriptor = None
        try:
            descriptor = os.open(parts[-1], FILE_FLAGS, dir_fd=parent)
            before = os.fstat(descriptor)
            if not stat.S_ISREG(before.st_mode):
                raise CaptureError("native input requires a regular file")
            self.budget.hash(before.st_size)
            digest, count = hashlib.sha256(), 0
            with self.budget.scratch(2 * CHUNK):
                while True:
                    block = os.read(descriptor, CHUNK)
                    if not block:
                        break
                    count += len(block)
                    if count > before.st_size:
                        raise CaptureError("native input grew during capture")
                    digest.update(block)
                if observer:
                    observer()
                current = os.stat(parts[-1], dir_fd=parent, follow_symlinks=False)
                if count != before.st_size or revision(before) != revision(os.fstat(descriptor)) or revision(current) != revision(before):
                    raise CaptureError("native input changed during capture")
            # Reopen all literal components from the root to catch parent replacement.
            reopened_parent = self._parent(parts[:-1])
            try:
                if revision(os.stat(parts[-1], dir_fd=reopened_parent, follow_symlinks=False)) != revision(before):
                    raise CaptureError("native input pathname changed during capture")
            finally:
                os.close(reopened_parent)
            self.verify_root()
            return {"path": name, "length": count, "digest": digest.hexdigest(), "executable": bool(before.st_mode & 0o111)}, revision(before)
        finally:
            if descriptor is not None:
                os.close(descriptor)
            os.close(parent)

    def _verify_file(self, name, content):
        if content:
            row, binding = self._read_file(name)
            if row != self.files[name] or binding != self._file_bindings[name]:
                raise CaptureError("native input differs from its captured identity")
        else:
            parts = name.split("/")
            parent = self._parent(parts[:-1])
            try:
                if revision(os.stat(parts[-1], dir_fd=parent, follow_symlinks=False)) != self._file_bindings[name]:
                    raise CaptureError("native input revision changed")
            finally:
                os.close(parent)

    def verify(self, content=True):
        self.verify_root()
        for name, (raw, identity) in self._alias_bindings.items():
            parts = name.split("/")
            parent = self._parent(parts[:-1])
            try:
                if revision(os.stat(parts[-1], dir_fd=parent, follow_symlinks=False)) != identity or os.readlink(parts[-1], dir_fd=parent) != raw:
                    raise CaptureError("native alias binding changed")
            finally:
                os.close(parent)
        for name in self.files:
            self._verify_file(name, content)
        from .namespace_verify import verify_searches
        verify_searches(self)
        self.verify_root()

    def _observe_absence(self, directory):
        if directory in self._directory_bindings:
            raise CaptureError("previously present native directory disappeared")
        with self.budget.scratch(6 * MAX_PATH + 128 * 64):
            parts = path(directory).split("/")
            descriptor = os.dup(self.fd)
            try:
                for index, part in enumerate(parts):
                    try:
                        child = os.open(part, DIR_FLAGS, dir_fd=descriptor)
                    except FileNotFoundError:
                        break
                    os.close(descriptor)
                    descriptor = child
                else:
                    raise CaptureError("absent native directory appeared during capture")
                parent = "/".join(parts[:index])
                missing = tuple(parts[index:])
                metadata = os.fstat(descriptor)
                identity = (metadata.st_dev, metadata.st_ino)
                expected = self._absent_directories.get(directory)
                if expected is not None and expected != (parent, missing):
                    raise CaptureError("an absent native directory component appeared")
                pinned = self._absence_parents.get(parent)
                if pinned is not None:
                    if pinned[1] != identity:
                        raise CaptureError("native absence parent was replaced")
                else:
                    if len(self._absence_parents) >= MAX_ABSENCE_PARENTS:
                        raise CaptureError("native absence parent count exceeded")
                    self.budget.reserve(256 + 6 * len(parent.encode()))
                    self._absence_parents[parent] = (descriptor, identity)
                    descriptor = None
                if expected is None:
                    self.budget.reserve(256 + 12 * len(directory.encode()))
                    self._absent_directories[directory] = (parent, missing)
            finally:
                if descriptor is not None:
                    os.close(descriptor)

    def candidates(self, directory, query):
        path(directory, empty=True)
        if len(query) != 1 or next(iter(query)) not in ("file", "library", "framework"):
            raise CaptureError("native search requires one known query")
        tag, value = next(iter(query.items()))
        path(value)
        if "/" in value or len(value.encode()) > 255:
            raise CaptureError("native query name exceeds its component bound")
        if directory in self._absent_directories:
            try:
                self._observe_absence(directory)
            except OSError as error:
                raise CaptureError("absent native directory became a different path kind") from error
            return [], 0
        if directory in self._directory_bindings:
            try:
                descriptor = self._parent(directory.split("/") if directory else [])
            except OSError as error:
                raise CaptureError("native search directory changed its path kind") from error
            try:
                current = os.fstat(descriptor)
                if (current.st_dev, current.st_ino) != self._directory_bindings[directory]:
                    raise CaptureError("native search directory changed")
            finally:
                os.close(descriptor)
        canonical, kind = ("", "directory") if not directory else self.resolve(directory, True)
        if kind == "absent":
            self._observe_absence(canonical)
            return [], 0
        if canonical in self._absent_directories:
            raise CaptureError("previously absent native directory appeared")
        if kind != "directory":
            raise CaptureError("search root requires a directory")
        descriptor = self._parent(canonical.split("/") if canonical else [])
        found, charge = [], 0
        try:
            before = os.fstat(descriptor)
            binding = (before.st_dev, before.st_ino)
            previous = self._directory_bindings.get(canonical)
            if previous is not None and previous != binding:
                raise CaptureError("native search directory changed")
            if previous is None:
                self.budget.reserve(256 + 6 * len(canonical.encode()))
                self._directory_bindings[canonical] = binding
            with os.scandir(descriptor) as entries:
                for entry in entries:
                    name = entry.name
                    self.budget.compare(len(os.fsencode(name)) + len(value.encode()))
                    matches = name == value if tag == "file" else name == value + ".framework" if tag == "framework" else name.startswith("lib" + value + ".") and len(name) > len(value) + 4
                    if matches:
                        # Record capacity is charged before appending each returned path.
                        selected = path(canonical + "/" + name if canonical else name)
                        if len(found) >= self.budget.limits.records:
                            raise CaptureError("native candidate count limit")
                        amount = 64 + 6 * len(selected.encode())
                        self.budget.reserve(amount)
                        charge += amount
                        found.append(selected)
            if revision(os.fstat(descriptor)) != revision(before):
                raise CaptureError("native search directory changed during enumeration")
            reopened = self._parent(canonical.split("/") if canonical else [])
            try:
                current = os.fstat(reopened)
                if (current.st_dev, current.st_ino) != binding:
                    raise CaptureError("native search directory pathname changed")
            finally:
                os.close(reopened)
            found.sort()
            return found, charge
        except BaseException:
            self.budget.release(charge)
            raise
        finally:
            os.close(descriptor)

    def capture_search(self, directory, query):
        directory, kind = ("", "directory") if not directory else self.resolve(directory, True)
        if kind not in ("directory", "absent"):
            raise CaptureError("search root requires a directory")
        candidates, charge = self.candidates(directory, query)
        tag, value = next(iter(query.items()))
        key = (directory, tag, value)
        if key in self.searches:
            previous = self.searches[key]
            equal = previous["candidates"] == candidates
            del candidates
            self.budget.release(charge)
            if not equal:
                raise CaptureError("native search changed between observations")
            return previous
        self.budget.record(512 + 6 * (len(directory.encode()) + len(value.encode())))
        for _ in candidates:
            self.budget.record(0)
        for candidate in candidates:
            canonical, kind = self.resolve(candidate)
            if tag == "framework":
                if kind != "directory":
                    raise CaptureError("framework candidate requires a directory")
                # The platform closure producer must add the used framework files.
            elif kind != "file":
                raise CaptureError("library candidate requires a file")
            else:
                self.capture_file(candidate)
        row = {"directory": directory, "query": query.copy(), "candidates": candidates}
        self.searches[key] = row
        return row

    def record(self, target, role):
        from configuration_catalog import _canonical
        # The admitted record count bounds the borrowed sort tables and the final
        # canonical serialization; location/revision bindings remain separate.
        count = len(self.files) + len(self.aliases) + len(self.searches)
        self.budget.reserve(512 + 8 * count)
        query_scratch = sum(512 + 6 * len(next(iter(v["query"].values())).encode()) for v in self.searches.values())
        with self.budget.scratch(64 * count + query_scratch + MAX_PATH):
            paths = sorted(self.files)
            for alias in self.aliases.values():
                alias_target = alias["target"]
                self.budget.compare(len(alias_target.encode()))
                if alias["kind"] == "file":
                    if alias_target not in self.files:
                        raise CaptureError("native file alias needs its captured target")
                else:
                    prefix = alias_target + "/"
                    at = bisect_left(paths, prefix)
                    if at == len(paths) or not paths[at].startswith(prefix):
                        raise CaptureError("native directory alias needs its captured closure")
            return {"schema": "rava.tool-data-inventory", "version": 1, "target": target, "role": role,
                    "files": [self.files[k] for k in sorted(self.files)],
                    "aliases": [self.aliases[k] for k in sorted(self.aliases)],
                    "searches": sorted(self.searches.values(), key=lambda v: (v["directory"], _canonical(v["query"])))}
