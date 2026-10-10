"""Host facts use the same exact OS fields as native prepared execution."""
import ctypes
import os
import sys

from .bounds import CaptureError
from .catalog_objects import digest

MAX_FACT = 4096
SCRATCH = 32 * MAX_FACT + 8192


def text(value):
    if type(value) is not str or not value or '\0' in value:
        raise CaptureError('native host facts require nonempty NUL-free text')
    try:
        length = len(value.encode('utf-8'))
    except UnicodeEncodeError as error:
        raise CaptureError('native host facts require UTF-8') from error
    if length > MAX_FACT:
        raise CaptureError('native host fact exceeds its byte bound')
    return value


def _sysctl(name):
    libc = ctypes.CDLL(None, use_errno=True)
    function = libc.sysctlbyname
    function.argtypes = [ctypes.c_char_p, ctypes.c_void_p, ctypes.POINTER(ctypes.c_size_t),
                         ctypes.c_void_p, ctypes.c_size_t]
    function.restype = ctypes.c_int
    buffer = ctypes.create_string_buffer(MAX_FACT + 1)
    size = ctypes.c_size_t(len(buffer))
    if function(name, buffer, ctypes.byref(size), None, 0) != 0:
        raise OSError(ctypes.get_errno(), 'read selected native host sysctl')
    if not 1 <= size.value <= len(buffer):
        raise CaptureError('native host sysctl returned an invalid length')
    raw = buffer.raw[:size.value]
    if raw[-1:] != b'\0' or b'\0' in raw[:-1]:
        raise CaptureError('native host sysctl requires one final NUL')
    try:
        return text(raw[:-1].decode('utf-8'))
    except UnicodeDecodeError as error:
        raise CaptureError('native host sysctl requires UTF-8') from error


def _glibc():
    libc = ctypes.CDLL(None)
    try:
        function = libc.gnu_get_libc_version
    except AttributeError as error:
        raise CaptureError('selected GNU ABI version is unavailable') from error
    function.argtypes = []
    function.restype = ctypes.POINTER(ctypes.c_ubyte)
    pointer = function()
    if not pointer:
        raise CaptureError('selected GNU ABI version is unavailable')
    # glibc owns this process-static terminated string. Inspect only through its
    # terminator, with the same field ceiling as the Rust host reader.
    for length in range(MAX_FACT + 1):
        if pointer[length] == 0:
            try:
                return text(ctypes.string_at(pointer, length).decode('utf-8'))
            except UnicodeDecodeError as error:
                raise CaptureError('native GNU ABI version requires UTF-8') from error
    raise CaptureError('native GNU ABI version exceeds its byte bound')


def facts(target, budget, image=None):
    """Return owned facts; the caller retains inspected OCI evidence separately."""
    with budget.scratch(SCRATCH):
        name = os.uname()
        if name.machine not in ('arm64', 'aarch64'):
            raise CaptureError('native qualification requires the selected aarch64 architecture')
        if target == 'aarch64-apple-darwin' and sys.platform == 'darwin':
            if image is not None:
                raise CaptureError('macOS native qualification has no OCI image input')
            os_name, abi = 'macos', 'darwin'
            version, build, abi_version = (_sysctl(key) for key in
                                          (b'kern.osproductversion', b'kern.osversion', b'kern.osrelease'))
        elif target == 'aarch64-unknown-linux-gnu' and sys.platform == 'linux':
            os_name, abi = 'linux', 'gnu'
            version, build, abi_version = name.release, name.version, _glibc()
        else:
            raise CaptureError('native qualification target differs from its running host')
        for value in (version, build, abi_version):
            text(value)
        if image is not None:
            if (type(image) is not dict or set(image) != {'kind', 'digest'} or image['kind'] != 'oci'):
                raise CaptureError('native qualification image requires the selected OCI identity')
            digest(image['digest'])
        budget.record(2048 + 6 * sum(len(value.encode()) for value in (version, build, abi_version)))
        return {'architecture':'aarch64', 'os':{'name':os_name, 'version':version, 'build':build},
                'abi':{'family':abi, 'version':abi_version}, 'image':image}


def oci_image(image, container, budget):
    """Join caller-admitted exact Docker image/container inspection records."""
    with budget.scratch(4096):
        if type(image) is not dict or type(container) is not dict:
            raise CaptureError('OCI qualification requires image and container inspection objects')
        identity = image.get('Id')
        if (type(identity) is not str or not identity.startswith('sha256:') or len(identity) != 71
                or container.get('Image') != identity or image.get('Architecture') != 'arm64'
                or image.get('Os') != 'linux'):
            raise CaptureError('qualified container differs from the selected aarch64 Linux image')
        digest(identity[7:])
        budget.record(512)
        return {'kind':'oci', 'digest':identity[7:]}
