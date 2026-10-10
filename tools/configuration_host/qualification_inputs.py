"""Pinned canonical headers and artifact preimages for explicit live runs."""
from dataclasses import dataclass

from configuration_catalog import TARGETS, _json
from .bounds import CaptureError
from .catalog_assembly import COMMON, fields, files, ordered, tagged
from .catalog_objects import digest, encode
from .linux_paths import captured_bytes

MAX_HEADER = 1024 * 1024


@dataclass(frozen=True)
class Document:
    data: bytes
    value: dict


def document(root, name, *, canonical=True):
    """Transfer original bytes and decoded owners out of the bounded read arena."""
    with captured_bytes(root,name,MAX_HEADER) as raw:
        charge = 4096 + 65 * len(raw)
        root.budget.reserve(charge)
        value = _decode(raw,root.budget,canonical)
        if value is None:
            root.budget.release(charge)
            raise CaptureError('qualification input is malformed or differs from its canonical bytes')
        return Document(raw,value)


def _decode(raw, budget, canonical):
    # Failed parse/encoding frames settle before the caller releases the arena.
    # The successful document transfers both its immutable bytes and decoded tree.
    try:
        value = _json(raw)
        if type(value) is not dict:
            return None
        encoded = encode(value,budget,MAX_HEADER)
        try:
            if canonical and encoded.data != raw:
                return None
        finally:
            charge = encoded.charge
            del encoded
            budget.release(charge)
        return value
    except (ValueError,TypeError,RecursionError):
        return None


class Loaded:
    """All pinned roots and this owner remain live through qualification."""
    def __init__(self, target, base_root, release_root):
        if target not in TARGETS or base_root.budget is not release_root.budget:
            raise CaptureError('live qualification requires its selected target and shared roots')
        self.budget = base_root.budget
        self.budget.record(16 * 1024)
        self.base_root, self.release_root = base_root, release_root
        self.base_document = document(base_root,'base-release.json')
        base = self.base_document.value
        fields(base,('schema','version','target',*COMMON,'language_profile','artifacts','objects'))
        tagged(base,'rava.base-release-inputs')
        if base['target'] != target:
            raise CaptureError('live base-release target differs from the selected host')
        for key in ('release_version','language_profile'):
            if type(base[key]) is not str or not base[key] or '\0' in base[key] or len(base[key].encode()) > 4096:
                raise CaptureError('live base release needs bounded version and language identities')
        fields(base['artifacts'],('compiler','reference','runtime'))
        selected = {}
        for key in ('compiler','core_catalog','private_bridge','expected_standard_bundle_digest'):
            identity = digest(base[key])
            if identity in selected:
                raise CaptureError('live base semantic roles must have distinct identities')
            selected[identity] = 'semantic-sources' if key in ('compiler','core_catalog') else (
                'private-bridge' if key == 'private_bridge' else 'standard-catalog')
        for identity in base['artifacts'].values():
            digest(identity)
            if identity in selected:
                raise CaptureError('live base artifact roles must have distinct identities')
            selected[identity] = 'artifact'
        ordered(base['objects'],lambda row: row['digest'])
        if len(base['objects']) != len(selected):
            raise CaptureError('live base object set differs from its exact roles')
        for row in base['objects']:
            fields(row,('digest','kind','length'))
            digest(row['digest'])
            if (selected.get(row['digest']) != row['kind'] or type(row['length']) is not int
                    or not 0 < row['length'] <= MAX_HEADER):
                raise CaptureError('live base object identity, kind or length differs')
        self.base, self.records = base, {}
        for role,identity in base['artifacts'].items():
            value = self._object(identity)
            fields(value,('schema','version',*COMMON,'target','role','entry','files'))
            tagged(value,'rava.base-artifact-inventory')
            if (value['target'] != target or value['role'] != role
                    or any(value[key] != base[key] for key in COMMON)):
                raise CaptureError('live artifact role or semantic identity differs')
            files(value['files'])
            name = 'bin/librava_runtime.a' if role == 'runtime' else 'bin/rava'
            if (len(value['files']) != 1 or value['files'][0]['path'] != name
                    or value['files'][0]['executable'] != (role != 'runtime')
                    or value['entry'] != (None if role == 'runtime' else {'path':name,'mode':role})):
                raise CaptureError('live artifact entry differs from its selected role')
        if self.records[base['artifacts']['compiler']][2]['files'] != self.records[base['artifacts']['reference']][2]['files']:
            raise CaptureError('live compiler and reference artifacts differ')
        self.release_document = document(release_root,'release.json',canonical=False)
        release = self.release_document.value
        if release.get('target') != target or release.get('version') != base['release_version']:
            raise CaptureError('live release header differs from its paired base identity')
        standard = release.get('standard_library')
        if (type(standard) is not dict or standard.get('toolchain_version') != base['release_version']
                or standard.get('language_profile') != base['language_profile']
                or standard.get('bundle_digest') != base['expected_standard_bundle_digest']
                or standard.get('bridge_digest') != base['private_bridge']):
            raise CaptureError('live Standard header differs from its paired base identity')
        self.standard_identity = standard
        self.verify()

    def _object(self, identity):
        row = next(row for row in self.base['objects'] if row['digest'] == identity)
        name = 'objects/' + identity
        parsed = document(self.base_root,name)
        actual = self.base_root.files[name]
        if actual['digest'] != identity or actual['length'] != row['length']:
            raise CaptureError('live base object differs from its original digest and byte length')
        self.records[identity] = (row['kind'],parsed.data,parsed.value)
        return parsed.value

    def all_records(self):
        """Admit deferred semantic preimages after native discovery settles."""
        self.verify()
        for row in self.base['objects']:
            if row['digest'] not in self.records:
                self._object(row['digest'])
        self.verify()
        return self.records

    def verify(self):
        self.base_root.verify(False)
        self.release_root.verify(False)
