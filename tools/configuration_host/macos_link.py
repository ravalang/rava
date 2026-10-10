"""Join selected Apple linker rows to pinned private and catalog input files."""
from dataclasses import dataclass
from .bounds import CaptureError
from .inventory import MAX_PATH, path
from .linux_paths import resolve_absolute
from .probe import MAX_OUTPUT

ROLES = frozenset(('sysroot', 'resource', 'library', 'framework', 'startup'))


@dataclass(frozen=True)
class LinkInput:
    slot: str | None
    root: object
    path: str
    member: str | None


@dataclass(frozen=True)
class LinkReceipt:
    rows: tuple[LinkInput, ...]
    runtime_observed: bool


class LinkInputs:
    def __init__(self, driver, object_root, runtime_root):
        self.driver, self.budget = driver, driver.probes.budget
        self.budget.record(1024)
        self.slots = {}
        for key, root in (('object', object_root), ('runtime', runtime_root)):
            if root.budget is not self.budget:
                raise CaptureError('Apple link inputs require the shared capture ledger')
            absolute = driver.slots[key]
            name, kind = resolve_absolute(root, absolute)
            if kind != 'file':
                raise CaptureError('Apple link input requires a regular file')
            captured = root.capture_file(name)
            self.budget.record(256 + 6 * (len(name.encode()) + len(absolute.encode())))
            self.slots[absolute] = (key, root, captured['path'])
        self.verify()

    def verify(self):
        for _, root, _ in self.slots.values():
            root.verify(False)

    def _file(self, absolute):
        selected = self.slots.get(absolute)
        if selected is not None:
            return selected
        best, width = None, -1
        for binding in self.driver.bindings:
            if binding.role not in ROLES:
                continue
            root = binding.root
            for base in (root.selected, root.canonical):
                self.budget.compare(64 + len(base.encode()) + len(absolute.encode()))
                if base == '/' or absolute.startswith(base + '/'):
                    if len(base) > width:
                        best, width = root, len(base)
                    elif len(base) == width and best is not root:
                        raise CaptureError('Apple link trace has ambiguous selected roots')
        if best is None:
            raise CaptureError('Apple link trace is outside selected data roots')
        try:
            name, kind = resolve_absolute(best, absolute)
        except OSError as error:
            raise CaptureError('Apple link trace input is unavailable') from error
        if kind != 'file' or name not in best.files:
            raise CaptureError('Apple link trace input is absent from captured closure')
        best.capture_file(name)
        return None, best, best.files[name]['path']

    def trace(self, raw, *, require_runtime=True):
        if not raw or len(raw) > MAX_OUTPUT:
            raise CaptureError('Apple link trace exceeds its byte bound')
        self.verify()
        with self.budget.scratch(16 * len(raw) + 4096):
            try:
                text = raw.decode('utf-8')
            except UnicodeDecodeError as error:
                raise CaptureError('Apple link trace requires UTF-8') from error
            if any(ord(c) < 32 and c != '\n' or ord(c) == 127 for c in text):
                raise CaptureError('Apple link trace contains a control character')
            lines = text.split('\n')
            if lines[-1] == '':
                lines.pop()
            seen, rows, object_seen, runtime_seen = set(), [], False, False
            for value in lines:
                if not value or not value.startswith('/') or len(value.encode()) > 2 * MAX_PATH + 3:
                    raise CaptureError('Apple link trace requires bounded absolute input rows')
                self.budget.compare(128 + 2 * len(value.encode()))
                if value in seen:
                    raise CaptureError('Apple link trace repeats an input/member row')
                seen.add(value)
                absolute, member = value, None
                if value.endswith(')') and '.a(' in value:
                    stem, member = value[:-1].rsplit('.a(', 1)
                    absolute = stem + '.a'
                    path(member)
                    if '/' in member or '(' in member or ')' in member:
                        raise CaptureError('Apple archive member requires an ordinary basename')
                if len(absolute.encode()) > MAX_PATH:
                    raise CaptureError('Apple link trace pathname exceeds its bound')
                slot, root, name = self._file(absolute)
                if slot == 'object':
                    if member is not None or object_seen:
                        raise CaptureError('Apple object input must appear once as an ordinary file')
                    object_seen = True
                elif slot == 'runtime':
                    runtime_seen = True
                amount = 256 + (0 if member is None else 6 * len(member.encode()))
                self.budget.record(amount)
                rows.append(LinkInput(slot, root, name, member))
            if not object_seen or require_runtime and not runtime_seen:
                raise CaptureError('Apple link trace omits a required object or runtime input')
            self.budget.reserve(256 + 16 * len(rows))
            result = LinkReceipt(tuple(rows), runtime_seen)
        self.verify()
        return result
