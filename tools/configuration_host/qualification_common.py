"""Fixed stages and private-input rules shared by native qualification."""
from contextlib import contextmanager
from dataclasses import dataclass
import os
import stat

from .bounds import CaptureError
from .inventory import MAX_PATH, revision

STAGES = (('exact', 'exact'), ('unicode', 'unicode'), ('collections', 'collections'),
          ('relocation', 'unicode'), ('environment', 'collections'))
HOSTILE = {key: '/rava-qualification-hostile/' + key.lower() for key in
           ('HOME', 'PATH', 'TMPDIR', 'SDKROOT', 'LIBRARY_PATH', 'CPATH',
            'C_INCLUDE_PATH', 'CPLUS_INCLUDE_PATH', 'RAVA_STANDARD_LIBRARY',
            'DYLD_LIBRARY_PATH', 'LD_LIBRARY_PATH', 'CLANG_CONFIG_FILE_SYSTEM_DIR',
            'CLANG_CONFIG_FILE_USER_DIR')}
HOSTILE_BYTES = {key.encode(): value.encode() for key, value in HOSTILE.items()}


@contextmanager
def hostile_environment(budget):
    """Keep exact selected child environments while perturbing parent defaults."""
    # Byte values are borrowed from the process environment before any decoding.
    # Restore their exact bytes, including inherited non-UTF-8 values.
    with budget.scratch(4096 + 8 * MAX_PATH * len(HOSTILE_BYTES)):
        original = {key: os.environb.get(key) for key in HOSTILE_BYTES}
        if any(value is not None and len(value) > MAX_PATH for value in original.values()):
            raise CaptureError('hostile-environment restoration value exceeds its bound')
        try:
            os.environb.update(HOSTILE_BYTES)
            yield
        finally:
            for key, value in original.items():
                if value is None:
                    os.environb.pop(key, None)
                else:
                    os.environb[key] = value
            del original, key, value


class Placeholder:
    def __init__(self, root):
        self.root = root
        self.fd = os.open('module.o', os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC,
                          0o600, dir_fd=root.fd)
        try:
            self.original = os.fstat(self.fd)
            root.verify_root()
        except BaseException:
            os.close(self.fd)
            raise

    def remove(self):
        self.root.verify_root()
        current = os.stat('module.o', dir_fd=self.root.fd, follow_symlinks=False)
        held = os.fstat(self.fd)
        if (not stat.S_ISREG(current.st_mode) or current.st_size or current.st_nlink != 1
                or revision(current) != revision(self.original)
                or revision(held) != revision(self.original)):
            raise CaptureError('native object placeholder changed during capture')
        os.unlink('module.o', dir_fd=self.root.fd)
        self.root.verify_root()

    def close(self):
        os.close(self.fd)


@dataclass(frozen=True)
class Completed:
    key: str
    prepared: object
    stage: object
    compile: object
    link: object
    link_inputs: object
    native: object

