"""Fixed original Rava inputs and exact paired compiler/reference receipts."""
from dataclasses import dataclass
import hashlib
import os
import stat

from configuration_catalog import _json
from .bounds import CaptureError
from .catalog_assembly import COMMON, fields, tagged
from .catalog_objects import digest, encode
from .inventory import FILE_FLAGS, MAX_PATH, path, revision

MAX_SOURCE = 64 * 1024
MAX_LLVM = 64 * 1024 * 1024
MAX_OUTPUT = 64 * 1024
EXPECTED = {'exact': b'27021597764222980\n', 'unicode': b'7\n', 'collections': b'42\n'}
SEMANTIC_FILES = {'catalog.json': 'expected_standard_bundle_digest',
                  'bridge.json': 'private_bridge',
                  'identity/compiler-sources.json': 'compiler',
                  'identity/core-catalog.json': 'core_catalog'}


@dataclass(frozen=True)
class Case:
    name: str
    source: bytes
    expected: bytes


def read_case(root, name):
    if name not in EXPECTED:
        raise CaptureError('qualification case is not one of the fixed sources')
    root.budget.record(MAX_SOURCE + 2048)
    descriptor = os.open(name + '.rava', FILE_FLAGS, dir_fd=root.fd)
    try:
        before = os.fstat(descriptor)
        if not stat.S_ISREG(before.st_mode) or before.st_size > MAX_SOURCE:
            raise CaptureError('qualification source must be a bounded regular file')
        data = os.read(descriptor, MAX_SOURCE)
        if len(data) != before.st_size or revision(os.fstat(descriptor)) != revision(before):
            raise CaptureError('qualification source changed during reading')
        root.verify_root()
        row = root.capture_file(name + '.rava')
        if revision(os.stat(name + '.rava',dir_fd=root.fd,follow_symlinks=False)) != revision(before):
            raise CaptureError('qualification source pathname changed during reading')
        root.budget.hash(len(data))
        if row['length'] != len(data) or row['digest'] != hashlib.sha256(data).hexdigest():
            raise CaptureError('qualification source differs from its captured bytes')
        root.budget.release(MAX_SOURCE - len(data))
        return Case(name, data, EXPECTED[name])
    finally:
        os.close(descriptor)


def receipt(raw, base, source, llvm, standard_manifest, budget):
    """Return an owned closed helper receipt after admission and exact joins."""
    if type(raw) is not bytes or not raw or len(raw) > MAX_OUTPUT:
        raise CaptureError('qualification helper receipt exceeds its output bound')
    charge = 4096 + 64 * len(raw)
    budget.reserve(charge)
    value = _admitted_receipt(raw,base,source,llvm,standard_manifest)
    if value is None:
        budget.release(charge)
        raise CaptureError('qualification helper receipt differs from its closed paired-input contract')
    return value


def _admitted_receipt(raw,base,source,llvm,standard_manifest):
    # The function frame and any parse-error traceback settle before its caller
    # releases the failed parse arena. Successful values transfer to that caller.
    try:
        value = _json(raw)
        fields(value, ('schema', 'version', 'target', 'language_profile', *COMMON,
                       'standard_payload_manifest', 'source', 'llvm'))
        tagged(value, 'rava.catalog-qualification-input')
        if any(value[key] != base[key] for key in ('target', 'language_profile', *COMMON)):
            raise CaptureError('qualification helper differs from paired release identity')
        digest(value['standard_payload_manifest'])
        if value['standard_payload_manifest'] != standard_manifest:
            raise CaptureError('qualification Standard payload membership differs from the helper')
        for key, actual, maximum in (('source',source,MAX_SOURCE),('llvm',llvm,MAX_LLVM)):
            row = value[key]
            fields(row, ('sha256', 'bytes'))
            digest(row['sha256'])
            if type(row['bytes']) is not int or not 0 <= row['bytes'] <= maximum:
                raise CaptureError('qualification helper byte length is invalid')
            if row['sha256'] != actual['digest'] or row['bytes'] != actual['length']:
                raise CaptureError('qualification helper source or LLVM differs from captured bytes')
        return value
    except (ValueError, TypeError, KeyError, RecursionError):
        return None


def clean(result, operation, expected):
    result.require_success()
    if result.stderr or result.stdout != expected:
        raise CaptureError('qualification ' + operation + ' output differs from its declared result')
    return result


def _create_source(root, data):
    if len(data) > MAX_SOURCE:
        raise CaptureError('qualification source exceeds its byte bound')
    descriptor = os.open('case.rava', os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC,
                         0o600, dir_fd=root.fd)
    try:
        remaining = memoryview(data)
        while remaining:
            written = os.write(descriptor, remaining)
            if written <= 0:
                raise CaptureError('qualification source write did not advance')
            remaining = remaining[written:]
        root.verify_root()
    finally:
        os.close(descriptor)
    return root.capture_file('case.rava')


def _standard(root, identity, base):
    """Capture the complete caller-admitted payload; retain its canonical digest."""
    fields(identity, ('catalog_schema', 'toolchain_version', 'language_profile', 'unicode_version',
                      'bundle_digest', 'bridge_digest', 'bridge_symbol', 'payload'))
    payload = identity['payload']
    if type(payload) is not list or not 1 <= len(payload) <= 65_536:
        raise CaptureError('qualification Standard payload needs a bounded nonempty list')
    previous, semantic_count = None, 0
    for row in payload:
        fields(row, ('path', 'bytes', 'sha256'))
        name = path(row['path']); digest(row['sha256'])
        if (type(row['bytes']) is not int or not 0 <= row['bytes'] < 1 << 64
                or (previous is not None and name <= previous)):
            raise CaptureError('qualification Standard rows need sorted unique paths and byte lengths')
        previous = name
        root.budget.compare(len(name.encode()) + 64)
        actual = root.capture_file(name)
        if actual['length'] != row['bytes'] or actual['digest'] != row['sha256']:
            raise CaptureError('qualification Standard file differs from its release payload')
        key = SEMANTIC_FILES.get(name)
        if key is not None:
            if actual['digest'] != base[key]:
                raise CaptureError('qualification Standard semantic file differs from its base release')
            semantic_count += 1
    if semantic_count != len(SEMANTIC_FILES):
        raise CaptureError('qualification Standard payload is missing a semantic file')
    encoded = encode(identity, root.budget, maximum=1024 * 1024)
    charge = encoded.charge
    try:
        root.budget.hash(len(encoded.data))
        return hashlib.sha256(encoded.data).hexdigest()
    finally:
        del encoded
        root.budget.release(charge)


class Inputs:
    """Paired release/helper objects remain pinned through every case call."""
    def __init__(self, base, records, release, helper, helper_entry, helper_digest,
                 standard, standard_identity, probes):
        budget = probes.budget
        if any(root.budget is not budget for root in (release,helper,standard)):
            raise CaptureError('qualification inputs require one shared ledger')
        with budget.scratch(16 * MAX_PATH + 4096):
            path(helper_entry); digest(helper_digest)
            budget.record(4096 + 6 * sum(len(value.encode()) for value in
                                        (helper_entry,standard.canonical,release.canonical,helper.canonical)))
            for role in ('compiler','reference','runtime'):
                expected = records[base['artifacts'][role]][2]['files'][0]
                actual = release.capture_file(expected['path'])
                if expected != actual:
                    raise CaptureError('qualification paired artifact differs from its base release')
            selected_helper = helper.capture_file(helper_entry)
            if selected_helper['digest'] != helper_digest or not selected_helper['executable']:
                raise CaptureError('qualification helper differs from its selected executable identity')
            self.standard_manifest = _standard(standard, standard_identity, base)
            self.base, self.probes, self.budget = base, probes, budget
            self.release, self.helper, self.standard = release, helper, standard
            self.helper_entry = helper_entry
            self.compiler = release.canonical.rstrip('/') + '/bin/rava'
            self.emitter = helper.canonical.rstrip('/') + '/' + helper_entry
            for value in (self.compiler,self.emitter,standard.canonical):
                if len(value.encode()) > MAX_PATH:
                    raise CaptureError('qualification input pathname exceeds its bound')
            self.verify()

    def verify(self):
        for root in (self.release,self.helper,self.standard):
            root.verify(False)

    def prepare(self, case, stage, environment):
        if stage.budget is not self.budget or case.name not in EXPECTED or case.expected != EXPECTED[case.name]:
            raise CaptureError('qualification case or stage differs from the selected inputs')
        if len(environment) > 64:
            raise CaptureError('qualification environment exceeds its binding count')
        with self.budget.scratch(16 * MAX_PATH + 8192):
            self.verify(); stage.verify(False)
            source = _create_source(stage,case.source)
            source_path = stage.canonical.rstrip('/') + '/case.rava'
            llvm_path = stage.canonical.rstrip('/') + '/module.ll'
            if max(len(source_path.encode()),len(llvm_path.encode())) > MAX_PATH:
                raise CaptureError('qualification stage pathname exceeds its bound')
            # The explicit Standard choice applies to both helper and compiler.
            child = dict(environment, RAVA_STANDARD_LIBRARY=self.standard.canonical)
            def run(arguments):
                self.verify(); stage.verify(False)
                try:
                    return self.probes.run(arguments,child,maximum=MAX_OUTPUT).require_success()
                finally:
                    self.verify(); stage.verify(False)
            emitted = run((self.emitter,source_path,self.standard.canonical,llvm_path))
            if emitted.stderr:
                raise CaptureError('qualification helper emitted diagnostics')
            size = os.stat('module.ll',dir_fd=stage.fd,follow_symlinks=False)
            if not stat.S_ISREG(size.st_mode) or size.st_size > MAX_LLVM:
                raise CaptureError('qualification LLVM requires a bounded regular file')
            llvm = stage.capture_file('module.ll')
            value = receipt(emitted.stdout,self.base,source,llvm,self.standard_manifest,self.budget)
            checked = clean(run((self.compiler,'check',source_path)),'check',b'')
            reference = clean(run((self.compiler,'reference',source_path)),'reference',case.expected)
            self.budget.record(2048)
            return Prepared(case,stage,source,llvm,value,emitted,checked,reference)


@dataclass(frozen=True)
class Prepared:
    case: Case
    stage: object
    source: dict
    llvm: dict
    helper_receipt: dict
    helper_result: object
    check_result: object
    reference_result: object

    def native_result(self, result):
        # The platform closure already consumed the separate loader trace.
        result.require_success()
        if result.stdout != self.case.expected or result.stdout != self.reference_result.stdout:
            raise CaptureError('qualification native output differs from its reference and oracle')
        return result
