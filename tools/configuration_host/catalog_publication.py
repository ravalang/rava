"""Pinned create-only publication of a complete catalog and local bindings."""
import hashlib
import os
from pathlib import Path
import stat

from .bounds import CaptureError
from .catalog_assembly import fields, ordered
from .catalog_objects import digest, encode
from .inventory import DIR_FLAGS, FILE_FLAGS, MAX_PATH, Root, _literal_directory, path, revision

PHYSICAL = frozenset(('artifact', 'native-tool', 'tool-data'))


def absolute(value):
    if type(value) is not str or not value.startswith('/') or '\0' in value:
        raise CaptureError('local catalog binding requires an absolute path')
    try:
        length = len(value.encode())
    except UnicodeEncodeError as error:
        raise CaptureError('local catalog binding requires UTF-8') from error
    if length > MAX_PATH:
        raise CaptureError('local catalog binding path exceeds its bound')
    if value != '/':
        path(value[1:])
    return value


def _bindings(objects, inventories, reports):
    if type(inventories) is not list or len(inventories) > 4096:
        raise CaptureError('local inventory bindings exceed their bound')
    ordered(inventories, lambda row: row['inventory'])
    for row in inventories:
        fields(row, ('inventory', 'root'))
        identity = digest(row['inventory'])
        absolute(row['root'])
        if identity not in objects or objects[identity].kind not in PHYSICAL:
            raise CaptureError('local inventory binding has no physical catalog object')
    if len(inventories) != sum(value.kind in PHYSICAL for value in objects.values()):
        raise CaptureError('local inventory bindings must cover every physical object')
    if type(reports) is not list or not reports or len(reports) > 64:
        raise CaptureError('local qualification reports exceed their bound')
    ordered(reports, absolute)


def _write(directory, name, data):
    descriptor = os.open(name, os.O_WRONLY | os.O_CREAT | os.O_EXCL |
                         os.O_NOFOLLOW | os.O_CLOEXEC, 0o644, dir_fd=directory)
    try:
        with memoryview(data) as view:
            offset = 0
            while offset < len(data):
                count = os.write(descriptor, view[offset:])
                if count == 0:
                    raise CaptureError('catalog output write made no progress')
                offset += count
        return revision(os.fstat(descriptor))
    finally:
        os.close(descriptor)


def _same_directory(parent, name, descriptor):
    current = os.stat(name, dir_fd=parent, follow_symlinks=False)
    expected = os.fstat(descriptor)
    if not stat.S_ISDIR(current.st_mode) or (current.st_dev, current.st_ino) != (expected.st_dev, expected.st_ino):
        raise CaptureError('catalog output directory pathname changed')


def _settle_file(directory, name, expected):
    descriptor = os.open(name, FILE_FLAGS, dir_fd=directory)
    try:
        if revision(os.fstat(descriptor)) != expected:
            raise CaptureError('catalog output file changed during publication')
    finally:
        os.close(descriptor)


def _private_store(selected, expected=None):
    descriptor = _literal_directory(absolute(selected))
    try:
        metadata = os.fstat(descriptor)
        if metadata.st_uid != os.geteuid() or metadata.st_mode & 0o077:
            raise CaptureError('host selection requires a private, current-user input store')
        if expected is not None:
            original = os.fstat(expected)
            if (metadata.st_dev, metadata.st_ino) != (original.st_dev, original.st_ino):
                raise CaptureError('host selection input store pathname changed')
        return descriptor
    except BaseException:
        os.close(descriptor)
        raise


def _selection(assembly, output, identity, selected):
    fields(selected, ('target', 'profile', 'input_store'))
    if (type(selected['target']) is not str or type(selected['profile']) is not str
            or (selected['target'], selected['profile']) not in assembly.rows):
        raise CaptureError('host selection requires a qualified catalog row')
    # Four paths, four small row records and their encoding coexist here.
    with assembly.budget.scratch(4096 + 24 * MAX_PATH):
        descriptor = _private_store(selected['input_store'])
        try:
            value = {'schema':'rava.host-selection', 'version':1, 'catalog':identity,
                     'catalog_file':absolute(output + '/catalog.json'),
                     'bindings_file':absolute(output + '/local-bindings.json'),
                     **selected,
                     'approved':[{'target':row['target'], 'profile':row['profile'],
                                  'qualification':row['qualification']}
                                 for _, row in sorted(assembly.rows.items())]}
            encoded = encode(value, assembly.budget, 64 * 1024)
            return encoded, descriptor
        except BaseException:
            os.close(descriptor)
            raise


def publish(assembly, destination, inventories, reports, *, selection=None):
    """Inputs are caller-admitted; partial output remains available on failure."""
    budget, objects = assembly.budget, assembly.objects.values
    # Fixed headers, bounded path validation, sorted borrowed references and
    # retained write observations coexist in this reservation.
    with budget.scratch(8192 + 512 * len(objects) + 16 * MAX_PATH):
        absolute(os.fspath(destination))
        destination = Path(destination)
        name = path(destination.name)
        _bindings(objects, inventories, reports)
        before = budget.retained
        try:
            parent = Root(destination.parent, budget)
        except BaseException:
            budget.release(budget.retained - before)
            raise
        parent_charge = budget.retained - before
        try:
            output = absolute(parent.canonical.rstrip('/') + '/' + name)
            prefix = output + '/objects/'
            maximum = len(prefix.encode()) + 64
            if maximum > MAX_PATH:
                raise CaptureError('published object pathname exceeds its bound')
            # Each new object-location string and dictionary remains live through
            # its encoding. Inventory/report rows are borrowed from the caller.
            with budget.scratch(2048 + len(objects) * (512 + 6 * maximum)):
                catalog = assembly.finish()
                local = selected = None
                directory = object_directory = store = None
                local_record = written = None
                try:
                    budget.hash(len(catalog.data))
                    identity = hashlib.sha256(catalog.data).hexdigest()
                    local_record = {'schema':'rava.local-catalog-bindings', 'version':1,
                                    'catalog':identity, 'inventories':inventories,
                                    'objects':[{'digest':key,'file':prefix+key} for key in sorted(objects)],
                                    'reports':reports}
                    local = encode(local_record, budget, 1024*1024)
                    del local_record
                    if selection is not None:
                        selected, store = _selection(assembly, output, identity, selection)
                    parent.verify_root()
                    os.mkdir(name, dir_fd=parent.fd)
                    directory = os.open(name, DIR_FLAGS, dir_fd=parent.fd)
                    os.mkdir('objects', dir_fd=directory)
                    object_directory = os.open('objects', DIR_FLAGS, dir_fd=directory)
                    written = []
                    for key in sorted(objects):
                        written.append((key, _write(object_directory, key, objects[key].data)))
                    catalog_revision = _write(directory, 'catalog.json', catalog.data)
                    local_revision = _write(directory, 'local-bindings.json', local.data)
                    if selected is not None:
                        selection_revision = _write(directory, 'host-selection.json', selected.data)
                    for key, expected in written:
                        _settle_file(object_directory, key, expected)
                    _settle_file(directory, 'catalog.json', catalog_revision)
                    _settle_file(directory, 'local-bindings.json', local_revision)
                    if selected is not None:
                        _settle_file(directory, 'host-selection.json', selection_revision)
                        current = _private_store(selection['input_store'], store)
                        os.close(current)
                    _same_directory(directory, 'objects', object_directory)
                    _same_directory(parent.fd, name, directory)
                    parent.verify_root()
                    del written
                finally:
                    local_record = written = None
                    if object_directory is not None:
                        os.close(object_directory)
                    if directory is not None:
                        os.close(directory)
                    if store is not None:
                        os.close(store)
                    if selected is not None:
                        charge = selected.charge
                        del selected
                        budget.release(charge)
                    if local is not None:
                        charge = local.charge
                        del local
                        budget.release(charge)
                    charge = catalog.charge
                    del catalog
                    budget.release(charge)
        finally:
            parent.close()
            del parent
            budget.release(parent_charge)
