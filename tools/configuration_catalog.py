"""Produce exact base-release inputs for the paired host catalog (P03-E)."""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import re
import stat

TARGETS = {"aarch64-apple-darwin", "aarch64-unknown-linux-gnu"}
MAX_RECORD = 1024 * 1024
MAX_INVENTORY = 64 * 1024 * 1024
MAX_RELEASE = 384 * 1024 * 1024
CHUNK = 64 * 1024
HEX = re.compile(r"[0-9a-f]{64}\Z")


def _fail(detail):
    raise ValueError(detail)


def _pairs(pairs):
    result = {}
    for name, value in pairs:
        if name in result:
            _fail("duplicate JSON field: " + name)
        result[name] = value
    return result


def _json(data):
    return json.loads(data, object_pairs_hook=_pairs, parse_constant=_fail)


def _canonical(value):
    def check(item):
        if item is None or type(item) in (bool, str):
            return
        if type(item) is int and 0 <= item <= (1 << 64) - 1:
            return
        if type(item) is list:
            for child in item:
                check(child)
            return
        if type(item) is dict and all(type(key) is str for key in item):
            for child in item.values():
                check(child)
            return
        _fail("inventory canonical value is unsupported")
    check(value)
    # Rava's existing canonical encoder retains DEL as its literal ASCII byte.
    data = json.dumps(value, ensure_ascii=True, sort_keys=True, separators=(",", ":"))
    data = re.sub(r'(\\+)u007f',
                  lambda match: match[1][:-1] + '\x7f' if len(match[1]) % 2 else match[0], data)
    return data.encode() + b"\n"


def _digest(data):
    return hashlib.sha256(data).hexdigest()


def _fields(value, expected):
    if type(value) is not dict or set(value) != set(expected):
        _fail("inventory fields differ")


def _bridge_profiles(bridge):
    fields = ("bridge_schema", "signature_table", "unicode_data_manifest_digest",
              "dependencies", "sources")
    present = type(bridge) is dict and "profiles" in bridge
    _fields(bridge, fields + (("profiles",) if present else ()))
    if not present:
        return
    profiles = bridge["profiles"]
    if type(profiles) is not list or len(profiles) > 256:
        _fail("bridge profiles exceed their shape or count bound")

    def text(value):
        if type(value) is not str or len(value.encode("utf-8")) > 4096:
            _fail("bridge profile text exceeds its shape or byte bound")

    for profile in profiles:
        _fields(profile, ("engines", "module", "profile", "unicode"))
        for name in ("module", "profile", "unicode"):
            text(profile[name])
        engines = profile["engines"]
        if type(engines) is not list or len(engines) > 4096:
            _fail("bridge profile engines exceed their shape or count bound")
        for engine in engines:
            _fields(engine, ("name", "version"))
            text(engine["name"])
            text(engine["version"])


def _path(value):
    if (type(value) is not str or not value or len(value.encode()) > 4096
            or value.startswith("/") or "\\" in value or "\0" in value
            or any(part in ("", ".", "..") for part in value.split("/"))):
        _fail("inventory path must be a contained relative POSIX path")
    return value


def _identity_rows(rows):
    if type(rows) is not list or not rows or len(rows) > 65_536:
        _fail("source inventory is empty or exceeds its row bound")
    previous = ""
    for row in rows:
        _fields(row, ("path", "bytes", "sha256"))
        path = _path(row["path"])
        if path <= previous:
            _fail("source inventory paths must be sorted and unique")
        previous = path
        if type(row["bytes"]) is not int or not 0 <= row["bytes"] < 1 << 64:
            _fail("source inventory length is invalid")
        if type(row["sha256"]) is not str or not HEX.fullmatch(row["sha256"]):
            _fail("source inventory digest is invalid")


def _revision(metadata):
    return (metadata.st_dev, metadata.st_ino, metadata.st_mode, metadata.st_nlink,
            metadata.st_size, metadata.st_mtime_ns, metadata.st_ctime_ns)


class _Root:
    def __init__(self, path):
        # The explicit host-selected alias resolves once; interior bindings are
        # subsequently opened only through this pinned directory descriptor.
        self.fd = os.open(Path(path).resolve(strict=True),
                          os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC)

    def close(self):
        os.close(self.fd)

    def open(self, path):
        parts = _path(path).split("/")
        parent = os.dup(self.fd)
        try:
            for part in parts[:-1]:
                child = os.open(part, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
                                | os.O_CLOEXEC | os.O_NONBLOCK, dir_fd=parent)
                os.close(parent)
                parent = child
            return os.open(parts[-1], os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC
                           | os.O_NONBLOCK, dir_fd=parent)
        finally:
            os.close(parent)

    def inspect(self, path, maximum, retain=False):
        descriptor = self.open(path)
        try:
            before = os.fstat(descriptor)
            if not stat.S_ISREG(before.st_mode) or before.st_size > maximum:
                _fail("release input is not a bounded regular file: " + path)
            digest = hashlib.sha256()
            content = bytearray() if retain else None
            count = 0
            while True:
                chunk = os.read(descriptor, min(CHUNK, maximum - count + 1))
                if not chunk:
                    break
                count += len(chunk)
                if count > maximum:
                    _fail("release input exceeds its byte bound: " + path)
                digest.update(chunk)
                if retain:
                    content.extend(chunk)
            if count != before.st_size or _revision(before) != _revision(os.fstat(descriptor)):
                _fail("release input changed while reading: " + path)
            # Reopen the pinned pathname to catch replacement during the read.
            current = self.open(path)
            try:
                if _revision(os.fstat(current)) != _revision(before):
                    _fail("release input pathname changed: " + path)
            finally:
                os.close(current)
            row = {"path": path, "length": count, "digest": digest.hexdigest(),
                   "executable": bool(before.st_mode & 0o111)}
            return row, bytes(content) if retain else None
        finally:
            os.close(descriptor)


def _publish(destination, objects, index):
    destination = Path(destination)
    name = _path(destination.name)
    parent = _Root(destination.parent)
    directory = object_directory = None
    try:
        os.mkdir(name, dir_fd=parent.fd)
        directory = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
                            | os.O_CLOEXEC, dir_fd=parent.fd)
        os.mkdir("objects", dir_fd=directory)
        object_directory = os.open("objects", os.O_RDONLY | os.O_DIRECTORY
                                   | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=directory)

        def write(fd, name, data):
            output = os.open(name, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
                             | os.O_CLOEXEC, 0o644, dir_fd=fd)
            with os.fdopen(output, "wb") as file:
                file.write(data)

        for identity, (_, data) in sorted(objects.items()):
            write(object_directory, identity, data)
        write(directory, "base-release.json", index)
    finally:
        if object_directory is not None:
            os.close(object_directory)
        if directory is not None:
            os.close(directory)
        parent.close()


def base_release(stage: Path, target: str, destination: Path) -> dict:
    """Hash a staged base release and publish new digest-addressed input records."""
    if target not in TARGETS:
        _fail("unsupported base release target")
    root = _Root(stage)
    try:
        _, release_bytes = root.inspect("release.json", MAX_RECORD, True)
        release = _json(release_bytes)
        if release["target"] != target:
            _fail("base release target differs from the explicit selection")
        standard_identity = release["standard_library"]
        payload = standard_identity["payload"]
        _identity_rows(payload)
        index = {row["path"]: row for row in payload}
        objects = {}

        def add(kind, data):
            identity = _digest(data)
            previous = objects.setdefault(identity, (kind, data))
            if previous != (kind, data):
                _fail("one digest has conflicting object roles")
            if sum(len(item[1]) for item in objects.values()) > MAX_INVENTORY:
                _fail("base release object inventory exceeds its bound")
            return identity

        def semantic(path, kind):
            expected = index.get(path)
            if expected is None:
                _fail("source identity preimage is absent from payload inventory: " + path)
            row, data = root.inspect("share/rava/stdlib/" + path, MAX_RECORD, True)
            if row["length"] != expected["bytes"] or row["digest"] != expected["sha256"]:
                _fail("source identity preimage differs from payload inventory: " + path)
            value = _json(data)
            if _canonical(value) != data:
                _fail("source identity preimage is not canonical: " + path)
            if kind == "semantic-sources":
                _fields(value, ("schema", "sources"))
                if type(value["schema"]) is not int or value["schema"] != 1:
                    _fail("source identity schema is unsupported")
                _identity_rows(value["sources"])
            return add(kind, data), value

        compiler, _ = semantic("identity/compiler-sources.json", "semantic-sources")
        core, _ = semantic("identity/core-catalog.json", "semantic-sources")
        bridge, bridge_value = semantic("bridge.json", "private-bridge")
        standard, catalog = semantic("catalog.json", "standard-catalog")
        _bridge_profiles(bridge_value)
        _fields(catalog, ("catalog_schema", "toolchain_version", "language_profile",
                          "unicode_profile", "unicode_data_manifest_digest", "bridge_digest", "modules"))
        if (type(bridge_value["bridge_schema"]) is not int or bridge_value["bridge_schema"] != 2
                or type(catalog["catalog_schema"]) is not int or catalog["catalog_schema"] != 1):
            _fail("Standard or bridge schema is unsupported")
        _identity_rows(bridge_value["sources"])
        version, language = release["version"], standard_identity["language_profile"]
        if (type(version) is not str or type(language) is not str
                or not version or not language or len(version) > 4096 or len(language) > 4096):
            _fail("release/profile identity is invalid")
        if (standard_identity["toolchain_version"] != version
                or catalog["toolchain_version"] != version
                or catalog["language_profile"] != language
                or catalog["bridge_digest"] != bridge
                or standard_identity["bridge_digest"] != bridge
                or standard_identity["bundle_digest"] != standard
                or bridge_value["unicode_data_manifest_digest"] != catalog["unicode_data_manifest_digest"]):
            _fail("release Standard and bridge identities differ")
        common = {"release_version": version, "compiler": compiler, "core_catalog": core,
                  "private_bridge": bridge, "expected_standard_bundle_digest": standard}
        artifacts = {}
        total = 0
        for role, name, executable in [("compiler", "rava", True), ("runtime", "librava_runtime.a", False)]:
            row, _ = root.inspect("bin/" + name, MAX_RELEASE - total)
            total += row["length"]
            expected = release["artifacts"][name]
            if row["length"] != expected["bytes"] or row["digest"] != expected["sha256"]:
                _fail("base artifact differs from release inventory: " + name)
            if row["executable"] != executable:
                _fail("base artifact executable mode differs from its role: " + name)
            roles = ("compiler", "reference") if role == "compiler" else ("runtime",)
            for selected_role in roles:
                record = {"schema": "rava.base-artifact-inventory", "version": 1,
                          **common, "target": target, "role": selected_role, "files": [row],
                          "entry": {"path": row["path"], "mode": selected_role} if executable else None}
                artifacts[selected_role] = add("artifact", _canonical(record))
        result = {"schema": "rava.base-release-inputs", "version": 1, "target": target,
                  **common, "language_profile": language, "artifacts": artifacts,
                  "objects": [{"digest": digest, "kind": kind, "length": len(data)}
                              for digest, (kind, data) in sorted(objects.items())]}
        _publish(destination, objects, _canonical(result))
        return result
    finally:
        root.close()
