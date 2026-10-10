"""Owned filesystem fixtures and receipt/preservation acceptance assertions."""
from __future__ import annotations

from dataclasses import dataclass
import hashlib
import os
from pathlib import Path
import stat
from typing import Any, Mapping, Optional


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def normalized_path(value: str) -> str:
    if not value or value.startswith('/') or '\x00' in value or '\\' in value:
        raise ValueError('InvalidPath')
    parts = value.split('/')
    if '..' in parts:
        raise ValueError('InvalidPath')
    result = '/'.join(part for part in parts if part not in ('', '.'))
    if not result:
        raise ValueError('path resolves to root; publication requires a file')
    return result


def read_regular(path: Path, maximum: int = 1024 * 1024) -> bytes:
    """Inspection never follows a symlink or blocks opening a FIFO."""
    flags = os.O_RDONLY | getattr(os, 'O_NOFOLLOW', 0) | getattr(os, 'O_NONBLOCK', 0)
    fd = os.open(str(path), flags)
    try:
        metadata = os.fstat(fd)
        if not stat.S_ISREG(metadata.st_mode) or metadata.st_size > maximum:
            raise ValueError('receipt target must be a bounded regular file')
        chunks = []
        count = 0
        while True:
            chunk = os.read(fd, min(65536, maximum + 1 - count))
            if not chunk:
                return b''.join(chunks)
            chunks.append(chunk)
            count += len(chunk)
            if count > maximum:
                raise ValueError('receipt target grew beyond limit')
    finally:
        os.close(fd)


def verify_receipt(receipt: Mapping[str, Any], target: Path, expected: bytes,
                   relative_path: str, persistence: str, atomic: Optional[bool] = None) -> None:
    actual = read_regular(target)
    if actual != expected:
        raise AssertionError('actual published bytes differ')
    required = dict(path=normalized_path(relative_path), byte_count=len(actual),
                    content_hash=sha256(actual), persistence=persistence)
    for name, expected_value in required.items():
        if name not in receipt or receipt[name] != expected_value:
            raise AssertionError('receipt mismatch: '+name)
    if type(receipt['byte_count']) is not int or type(receipt.get('atomic')) is not bool:
        raise AssertionError('receipt field type mismatch')
    if atomic is not None and receipt['atomic'] != atomic:
        raise AssertionError('receipt atomicity differs')


@dataclass
class Fixture:
    root: Path
    input: Path
    output: Path
    outside: Path
    cwd: Path
    content: bytes
    sentinel: bytes

    @classmethod
    def create(cls, root: Path) -> 'Fixture':
        root.mkdir(parents=True, exist_ok=False)
        paths = [root/name for name in ('input', 'output', 'outside', 'launch-cwd')]
        for path in paths:
            path.mkdir()
        source, output, outside, cwd = paths
        (source/'nested').mkdir()
        (output/'nested').mkdir()
        content = 'Olá, independent M05!\n'.encode('utf-8')
        sentinel = b'preserve-existing\x00\xff\n'
        (source/'nested'/'input.txt').write_bytes(content)
        (source/'malformed.bin').write_bytes(b'\xc0\xaf\xed\xa0\x80\xff')
        (source/'empty').write_bytes(b'')
        (source/'ascii.txt').write_bytes(b'independent stream bytes\n')
        (source/'over-limit').write_bytes(b'x'*257)
        (output/'existing').write_bytes(sentinel)
        (outside/'sentinel').write_bytes(sentinel)
        (source/'escape').symlink_to(outside/'sentinel')
        (source/'escape-dir').symlink_to(outside, target_is_directory=True)
        os.link(str(outside/'sentinel'), str(source/'hardlink'))
        os.mkfifo(str(source/'fifo'))
        (output/'escape').symlink_to(outside/'sentinel')
        return cls(root, source, output, outside, cwd, content, sentinel)

    def manifest(self, persistence: str = 'written', maximum: int = 1048576) -> Path:
        if persistence not in ('accepted', 'written', 'durable') or maximum <= 0:
            raise ValueError('invalid fixture grant')
        path = self.root/'rava.toml'
        path.write_text('[project]\nname = "m05-owned-fixture"\nlanguage = "0.0.1"\n'
                        'unicode = "16.0.0"\nmarkdown = "commonmark-0.31.2-safe"\n'
                        '[grants.input]\nkind = "file-read"\nroot = "./input"\n'
                        'maximum_bytes = '+str(maximum)+'\n'
                        '[grants.output]\nkind = "file-write"\nroot = "./output"\n'
                        'maximum_bytes = '+str(maximum)+'\npersistence = "'+persistence+'"\n')
        return path

    def preserved(self) -> None:
        for path in (self.output/'existing', self.outside/'sentinel'):
            if read_regular(path) != self.sentinel:
                raise AssertionError('protected fixture changed: '+str(path))


def tree_snapshot(root: Path) -> dict:
    """Snapshot owned fixture metadata/content without following links or FIFOs."""
    result={}
    for path in sorted(root.rglob('*')):
        name=path.relative_to(root).as_posix()
        metadata=path.lstat()
        if stat.S_ISLNK(metadata.st_mode): result[name]=('symlink',os.readlink(str(path)))
        elif stat.S_ISDIR(metadata.st_mode): result[name]=('directory',)
        elif stat.S_ISREG(metadata.st_mode): result[name]=('file',sha256(read_regular(path)))
        elif stat.S_ISFIFO(metadata.st_mode): result[name]=('fifo',)
        else: result[name]=('special',metadata.st_mode)
    return result
