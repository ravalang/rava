"""Original Linux loader paths and reads through the selected pinned root."""
from contextlib import contextmanager
import os
import stat
from .bounds import CaptureError
from .inventory import FILE_FLAGS, MAX_LINKS, MAX_PARTS, MAX_PATH, path, revision


def resolve_absolute(root, absolute, *, allow_missing=False):
    """Resolve aliases before applying each later parent path component."""
    def relative(value):
        if not value.startswith('/') or len(value.encode()) > MAX_PATH or '\\' in value or '\0' in value:
            raise CaptureError('loader path requires a bounded absolute pathname')
        for base in (root.canonical, root.selected):
            if base == '/':
                return value[1:]
            if value == base or value.startswith(base + '/'):
                return value[len(base):].lstrip('/')
        raise CaptureError('loader path escapes its selected root')

    def walk(parts, active):
        if len(parts) > MAX_PARTS:
            raise CaptureError('loader path component count exceeded')
        current, kind = [], 'directory'
        for index, part in enumerate(parts):
            if part in ('', '.'):
                continue
            if part == '..':
                if kind != 'directory' or not current:
                    raise CaptureError('loader parent path escapes its selected root')
                current.pop()
                continue
            if kind != 'directory':
                raise CaptureError('loader file is used as a directory')
            path(part)
            parent = root._parent(current)
            try:
                try:
                    before = os.stat(part, dir_fd=parent, follow_symlinks=False)
                except FileNotFoundError:
                    if not allow_missing:
                        raise
                    remaining = parts[index:]
                    if any(value in ("", ".", "..") for value in remaining):
                        raise CaptureError('absent loader path requires ordinary remaining components')
                    return '/'.join((*current, *remaining)), 'absent'
                if stat.S_ISLNK(before.st_mode):
                    logical = '/'.join((*current, part))
                    if logical in active or len(active) >= MAX_LINKS:
                        raise CaptureError('loader alias cycle or depth limit')
                    raw = os.readlink(part, dir_fd=parent)
                    if len(raw.encode()) > MAX_PATH or '\0' in raw or '\\' in raw:
                        raise CaptureError('loader alias target exceeds its bound')
                    target_parts = relative(raw).split('/') if raw.startswith('/') else [*current, *raw.split('/')]
                    canonical, kind = walk(target_parts, (*active, logical))
                    if revision(os.stat(part, dir_fd=parent, follow_symlinks=False)) != revision(before):
                        raise CaptureError('loader alias changed during resolution')
                    if not canonical or kind == 'absent':
                        raise CaptureError('loader alias must name an existing inventory member')
                    root._retain_alias(logical, canonical, kind, raw, revision(before))
                    current = canonical.split('/')
                else:
                    current.append(part)
                    if stat.S_ISDIR(before.st_mode):
                        kind = 'directory'
                    elif stat.S_ISREG(before.st_mode):
                        kind = 'file'
                    else:
                        raise CaptureError('loader input requires a regular file or directory')
                if index < len(parts) - 1 and kind != 'directory':
                    raise CaptureError('loader file is used as a directory')
            finally:
                os.close(parent)
        return '/'.join(current), kind

    with root.budget.scratch(MAX_LINKS * (4 * MAX_PATH + 2048)):
        result = walk(relative(absolute).split('/'), ())
        path(result[0], empty=True)
        root.verify_root()
        return result


@contextmanager
def captured_bytes(root, name, maximum, *, prefix=False):
    """Keep bounded bytes and the pinned file revision alive through parsing."""
    row = root.capture_file(name)
    if not 0 < maximum <= 1024 * 1024 or (row['length'] > maximum and not prefix):
        raise CaptureError('link input exceeds its bounded reader')
    length = min(row['length'], maximum)
    with root.budget.scratch(3 * length + 256):
        parts = row['path'].split('/')
        parent = root._parent(parts[:-1])
        descriptor = None
        try:
            descriptor = os.open(parts[-1], FILE_FLAGS, dir_fd=parent)
            if revision(os.fstat(descriptor)) != root._file_bindings[row['path']]:
                raise CaptureError('link input changed before reading')
            buffer = bytearray(length)
            offset = 0
            while offset < length:
                block = os.read(descriptor, length - offset)
                if not block:
                    raise CaptureError('link input was truncated')
                buffer[offset:offset + len(block)] = block
                offset += len(block)
            if revision(os.fstat(descriptor)) != root._file_bindings[row['path']]:
                raise CaptureError('link input changed while reading')
            root._verify_file(row['path'], False)
            raw = bytes(buffer)
            yield raw
            root._verify_file(row['path'], False)
            root.verify_root()
        finally:
            if descriptor is not None:
                os.close(descriptor)
            os.close(parent)
