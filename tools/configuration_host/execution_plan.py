"""Closed, bounded execution inputs and complete frozen-source checks."""
from dataclasses import dataclass
import hashlib
import os
from pathlib import Path
import re

from qualify_stdlib import check_source
from .bounds import CaptureError
from .catalog_assembly import fields
from .catalog_objects import digest
from .execution_io import location, read_json, text
from .inventory import path
from .qualification_live import ENTRIES

MACOS = 'aarch64-apple-darwin'
LINUX = 'aarch64-unknown-linux-gnu'
PROFILES = ('development', 'release')
REQUIRED_ENV = ('PATH', 'HOME', 'CARGO_HOME', 'RUSTUP_HOME', 'TMPDIR')


def native(value, target):
    fields(value, ('tool', 'sysroot', 'resource', 'entries'))
    for key in ('tool', 'sysroot', 'resource'):
        location(value[key])
    fields(value['entries'], ENTRIES[target])
    for value_entry in value['entries'].values():
        path(text(value_entry))
    if target == LINUX and (value['tool'] != '/' or value['sysroot'] != '/'):
        raise CaptureError('Linux qualification requires the selected root policy layout')


def environment(value):
    if type(value) is not dict or not len(REQUIRED_ENV) <= len(value) <= 64:
        raise CaptureError('execution requires a bounded explicit build environment')
    if not set(REQUIRED_ENV) <= value.keys():
        raise CaptureError('execution build environment lacks a required field')
    for key, item in value.items():
        text(key); text(item)
        if not key or '=' in key:
            raise CaptureError('execution environment name is invalid')
    for key in REQUIRED_ENV[1:]:
        location(value[key])


def validate(value):
    fields(value, ('schema', 'version', 'workspace', 'source_manifest', 'output', 'macos', 'linux'))
    if value['schema'] != 'rava.host-qualification-execution' or type(value['version']) is not int or value['version'] != 1:
        raise CaptureError('execution plan schema differs')
    for key in ('workspace', 'source_manifest', 'output'):
        location(value[key])
    mac, linux = value['macos'], value['linux']
    fields(mac, ('target_directory', 'build_environment', 'native'))
    location(mac['target_directory']); environment(mac['build_environment']); native(mac['native'], MACOS)
    fields(linux, ('docker', 'image', 'registry', 'tree_sitter', 'wasi_stdlib', 'native'))
    for key in ('docker', 'registry', 'tree_sitter', 'wasi_stdlib'):
        location(linux[key])
    image = text(linux['image'])
    if re.fullmatch(r'sha256:[0-9a-f]{64}', image) is None:
        raise CaptureError('execution requires an immutable local image identity')
    native(linux['native'], LINUX)


def manifest(value):
    fields(value, ('commit', 'timestamp', 'files'))
    if (type(value['commit']) is not str or re.fullmatch(r'[0-9a-f]{40}', value['commit']) is None
            or type(value['timestamp']) is not int or not 0 <= value['timestamp'] < 1 << 63):
        raise CaptureError('execution source requires an exact commit and timestamp')
    names = value['files']
    if type(names) is not dict or not 0 < len(names) <= 65_536:
        raise CaptureError('execution source inventory count exceeds its bound')
    for name, identity in names.items():
        path(text(name)); digest(identity)


def disjoint_output(value):
    """Validate generated scope against source/build and concrete mounted inputs.

    Host tool roots may be '/' and contain the output by definition; only their
    explicitly selected input entries participate in this disjointness check.
    """
    output = Path(value['output'])
    if output.exists() or output.is_symlink():
        raise CaptureError('execution requires an absent output directory')
    parent = output.parent.resolve(strict=True)
    if not parent.is_dir():
        raise CaptureError('execution output parent must be a directory')
    selected = parent / output.name
    paths = [value['workspace'], value['macos']['target_directory'], value['source_manifest'],
             value['linux']['registry'], value['linux']['tree_sitter'], value['linux']['wasi_stdlib'],
             value['linux']['docker']]
    mac_native = value['macos']['native']
    paths += [str(Path(mac_native['tool']) / item) for item in mac_native['entries'].values()]
    paths += [mac_native['sysroot'], mac_native['resource']]
    for item in paths:
        physical = Path(item).resolve(strict=True)
        if selected == physical or selected.is_relative_to(physical) or physical.is_relative_to(selected):
            raise CaptureError('execution output overlaps an input or Cargo directory')
    return selected


@dataclass(frozen=True)
class Plan:
    raw: bytes
    value: dict
    source_raw: bytes
    source: dict
    digest: str
    source_digest: str
    output: Path

    def check(self):
        if hashlib.sha256(self.source_raw).hexdigest() != self.source_digest:
            raise CaptureError('execution source manifest bytes changed')
        return check_source(Path(self.value['workspace']), self.source)


def load(filename, budget):
    raw, value = read_json(filename, 64*1024, budget)
    validate(value)
    source_raw, source = read_json(value['source_manifest'], 1024*1024, budget)
    manifest(source)
    output = disjoint_output(value)
    result = Plan(raw, value, source_raw, source, hashlib.sha256(raw).hexdigest(),
                  hashlib.sha256(source_raw).hexdigest(), output)
    result.check()
    return result


def build_environment(value, target, target_directory, root):
    """Copy explicit values, then retain the fixed effective build controls."""
    result = dict(value['build_environment'])
    with Path(root, 'rust-toolchain.toml').open('rb') as stream:
        pin = stream.read(4097)
    if len(pin) > 4096:
        raise CaptureError('execution toolchain pin exceeds its bound')
    match = re.search(rb'^channel\s*=\s*"([^"]+)"', pin, re.M)
    if match is None or match[1] != b'1.96.0':
        raise CaptureError('execution requires the reviewed Rust toolchain pin')
    result.update(CARGO_NET_OFFLINE='true', CARGO_BUILD_JOBS='6', CARGO_INCREMENTAL='0',
                  CARGO_TARGET_DIR=str(target_directory), RUSTUP_TOOLCHAIN=match[1].decode('ascii'),
                  RUST_TEST_THREADS='6', PYTHONDONTWRITEBYTECODE='1',
                  RAVA_CLANG=str(Path(value['native']['tool']) / value['native']['entries']['cc']))
    return result
