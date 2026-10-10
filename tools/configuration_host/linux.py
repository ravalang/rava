"""Captured Linux tool, ELF loader-context and GNU link-input closure."""
from dataclasses import dataclass
from .bounds import CaptureError
from .closure import _depth
from .elf import readelf, loader_list, loader_diagnostics
from .inventory import MAX_PATH, path
from .libraries import MAX_INPUT, gnu_inputs
from .linux_paths import captured_bytes, resolve_absolute


@dataclass(frozen=True)
class Input:
    root: object
    path: str
    kind: str
    elf: object = None


@dataclass(frozen=True)
class Edge:
    parent: int
    candidates: tuple[int, ...]


@dataclass(frozen=True)
class Context:
    executable: int
    mapping: tuple
    files: tuple[int, ...]


class LinuxClosure:
    """One shared ledger owns capture, normalized dependencies and probe evidence."""
    def __init__(self, driver, inspector, loader):
        self.driver = driver
        self.tool, self.sdk, self.budget = driver.tool, driver.sdk, driver.probes.budget
        self.probes, self.policy = driver.probes, driver.tool
        if driver.target != 'aarch64-unknown-linux-gnu':
            raise CaptureError('Linux closure requires the selected driver and shared ledger')
        for entry in (inspector, loader):
            path(entry)
            if not self.tool.files.get(entry, {}).get('executable'):
                raise CaptureError('ELF inspector and loader require captured executable entries')
        self.inspector, self.loader = inspector, loader
        self.budget.record(2048)
        self.files, self.known, self.edges, self.contexts = [], {}, [], []
        self._context_keys = set()
        self._script_done = set()
        self._policy_ready = False
        self._extra_roots = []

    def _verify(self):
        self.driver._verify()
        self.policy.verify(False)
        for root in self._extra_roots:
            root.verify(False)

    def _probe(self, entry, arguments):
        self._verify()
        try:
            result = self.probes.run((self.absolute(self.tool, entry), *arguments), self.driver.environment).require_success()
            if result.stderr:
                raise CaptureError('ELF probe returned unexpected diagnostic output')
            return result.stdout
        finally:
            self._verify()

    @staticmethod
    def absolute(root, name):
        return root.canonical.rstrip('/') + '/' + name

    def _node(self, root, name):
        if root.budget is not self.budget:
            raise CaptureError('Linux input requires the shared capture ledger')
        if root is not self.tool and root is not self.sdk and root not in self._extra_roots:
            self.budget.reserve(64)
            self._extra_roots.append(root)
        row = root.capture_file(name)
        key = (id(root), row['path'])
        if key in self.known:
            return self.known[key]
        self.budget.record(512 + 6 * len(row['path'].encode()))
        with captured_bytes(root, row['path'], 8, prefix=True) as magic:
            if magic.startswith(b'\x7fELF'):
                raw = self._probe(self.inspector, ('-W', '-h', '-l', '-d', self.absolute(root, row['path'])))
                elf, kind = readelf(raw, self.budget), 'elf'
            elif magic == b'!<arch>\n':
                elf, kind = None, 'archive'
            elif magic == b'!<thin>\n':
                raise CaptureError('thin archives require external members and are unsupported')
            else:
                elf, kind = None, 'script'
        root.capture_file(row['path'])
        index = len(self.files)
        self.files.append(Input(root, row['path'], kind, elf))
        self.known[key] = index
        return index

    def _absolute_node(self, root, absolute):
        name, kind = resolve_absolute(root, absolute)
        if kind != 'file':
            raise CaptureError('resolved ELF dependency requires a regular file')
        return self._node(root, name)

    def policy_inputs(self):
        """Seal cache/preload inputs before querying the interpreter."""
        if self._policy_ready:
            return
        for name in ('ld.so.cache', 'ld.so.preload'):
            row = self.policy.capture_search('etc', {'file': name})
            if name == 'ld.so.preload' and row['candidates']:
                raise CaptureError('selected Linux profile requires an absent loader preload file')
        for option in ('--help', '--version'):
            self._probe(self.loader, (option,))
        raw = self._probe(self.loader, ('--list-diagnostics',))
        self._policy_diagnostics = loader_diagnostics(raw, self.budget)
        directory = next(value for key, value in self._policy_diagnostics if key == 'path.sysconfdir')
        interpreter = next(value for key, value in self._policy_diagnostics if key == 'path.rtld')
        if directory != self.absolute(self.tool, 'etc'):
            raise CaptureError('loader policy directory differs from captured policy inputs')
        observed_loader, kind = resolve_absolute(self.tool, interpreter)
        if kind != 'file' or observed_loader != self.loader:
            raise CaptureError('loader policy interpreter differs from the selected loader')
        self._policy_ready = True

    def executable(self, root, name, *, dependency_root=None):
        """Validate NEEDED against one executable's complete inherited search context."""
        self.policy_inputs()
        dependency_root = dependency_root or root
        start = self._node(root, name)
        context_key = (start, id(dependency_root))
        if context_key in self._context_keys:
            return start
        node = self.files[start]
        if node.kind != 'elf' or node.elf.kind not in ('EXEC', 'DYN'):
            raise CaptureError('selected executable must be an executable ELF input')
        self.budget.record(256)
        self._context_keys.add(context_key)
        if not node.elf.needed and node.elf.interpreter is None:
            self.contexts.append(Context(start, (), ()))
            return start
        if node.elf.interpreter is not None:
            interpreter = self._absolute_node(dependency_root, node.elf.interpreter)
            expected, kind = resolve_absolute(self.tool, self.absolute(self.tool, self.loader))
            if kind != 'file' or self.absolute(dependency_root, self.files[interpreter].path) != self.absolute(self.tool, expected):
                raise CaptureError('executable interpreter differs from the selected loader')
        raw = self._probe(self.loader, ('--list', self.absolute(root, node.path)))
        mapping = loader_list(raw, self.budget)
        # Every map row enters capture, including dependencies first reached by
        # an inherited RPATH. The row names preserve this executable's authority.
        self.budget.reserve(512 + 96 * len(mapping))
        by_name, selected = {}, []
        for mapped in mapping:
            child = self._absolute_node(dependency_root, mapped.path)
            if mapped.requested_path is not None:
                requested = self._absolute_node(dependency_root, mapped.requested_path)
                selected_loader = self.absolute(self.tool, self.loader)
                if requested != child or self.absolute(dependency_root, self.files[child].path) != selected_loader:
                    raise CaptureError('absolute loader row differs from the selected interpreter')
            if self.files[child].kind != 'elf' or self.files[child].elf.kind != 'DYN':
                raise CaptureError('loader map member requires a shared ELF input')
            by_name[mapped.name] = child
            selected.append(child)
        for parent in (start, *selected):
            info = self.files[parent].elf
            children = []
            self.budget.record(128 + 16 * len(info.needed))
            for name in info.needed:
                child = by_name.get(name)
                if child is None:
                    raise CaptureError('ELF NEEDED name is absent from its executable loader context')
                children.append(child)
            self.edges.append(Edge(parent, tuple(children)))
        self.budget.reserve(128 + 8 * len(selected))
        self.contexts.append(Context(start, mapping, tuple(selected)))
        return start

    def tools(self):
        for entry in (self.driver.entry, self.driver.linker, self.inspector, self.loader):
            self.executable(self.tool, entry)
        return self

    def _script_candidates(self, item, directories):
        name = item.name
        if item.kind == 'path' and (name.startswith('/') or name.startswith('=/')):
            return (self._absolute_node(self.sdk, name.removeprefix('=')),)
        if item.kind == 'path' and '/' in name:
            raise CaptureError('GNU relative script input requires a bare filename')
        query = {'library' if item.kind == 'library' else 'file': name}
        result = []
        self.budget.record(128)
        for row in directories:
            root = row['inventory']
            search = root.capture_search(row['path'], query)
            for name in search['candidates']:
                self.budget.reserve(16)
                result.append(self._node(root, name))
        if not result:
            raise CaptureError('GNU script input has no captured candidate')
        self.budget.reserve(64 + 8 * len(result))
        return tuple(result)

    def link_inputs(self, capture):
        command = capture.settings['driver_commands'][1]['commands'][0]
        directories = []
        for argument in command['arguments']:
            value = argument.get('inventory_directory', argument.get('prefixed_directory'))
            if value and value['role'] == 'library-search':
                directories.append(value)
        if not directories:
            raise CaptureError('Linux link closure needs ordered explicit search roots')
        for seed in capture.link_seeds:
            self._node(seed['inventory'], seed['path'])
        current = 0
        while current < len(self.files):
            node = self.files[current]
            if node.kind == 'script' and current not in self._script_done:
                self.budget.record(64)
                self._script_done.add(current)
                with captured_bytes(node.root, node.path, MAX_INPUT) as raw:
                    inputs = gnu_inputs(raw, self.budget)
                for item in inputs:
                    candidates = self._script_candidates(item, directories)
                    self.budget.record(128 + 8 * len(candidates))
                    self.edges.append(Edge(current, candidates))
            current += 1
        self.depth()
        return self

    def depth(self):
        return _depth(self.files, self.edges, self.budget)

    def replay(self):
        """Repeat actual maps immediately before catalog approval or tool use."""
        self._verify()
        raw = self._probe(self.loader, ('--list-diagnostics',))
        before = self.budget.retained
        observed = loader_diagnostics(raw, self.budget)
        equal = observed == self._policy_diagnostics
        del observed
        self.budget.release(self.budget.retained - before)
        if not equal:
            raise CaptureError('ELF loader policy changed before publication')
        for context in self.contexts:
            if not context.mapping:
                continue
            node = self.files[context.executable]
            raw = self._probe(self.loader, ('--list', self.absolute(node.root, node.path)))
            before = self.budget.retained
            actual = loader_list(raw, self.budget)
            equal = actual == context.mapping
            del actual
            self.budget.release(self.budget.retained - before)
            if not equal:
                raise CaptureError('ELF loader resolution changed before publication')
        self._verify()

    def link_trace(self, raw):
        """Join GNU -t inputs to the completed closure and two private build slots."""
        if not raw or len(raw) > MAX_INPUT:
            raise CaptureError('native link trace exceeds its bound')
        with self.budget.scratch(8 * len(raw) + 1024):
            try:
                lines = raw.decode('utf-8').splitlines()
            except UnicodeDecodeError as error:
                raise CaptureError('native link trace requires UTF-8') from error
            slots = {self.driver.slots[key]: key for key in ('object', 'runtime')}
            observed, joined = set(), []
            for value in lines:
                if value in slots:
                    if value in observed:
                        raise CaptureError('native link trace repeats a private input')
                    observed.add(value)
                    continue
                candidates = []
                for binding in self.driver.bindings:
                    if binding.role == 'tool':
                        continue
                    base = binding.root.canonical
                    if base == '/' or value.startswith(base + '/'):
                        candidates.append((len(base), binding.root))
                if not candidates:
                    raise CaptureError('native link trace input is outside selected roots')
                candidates.sort(key=lambda row: row[0], reverse=True)
                if len(candidates) > 1 and candidates[0][0] == candidates[1][0]:
                    raise CaptureError('native link trace input has ambiguous roots')
                root = candidates[0][1]
                name, kind = resolve_absolute(root, value)
                index = self.known.get((id(root), name))
                if kind != 'file' or index is None:
                    raise CaptureError('native link trace input is absent from captured closure')
                root.capture_file(name)
                self.budget.record(32)
                joined.append(index)
            if observed != set(slots):
                raise CaptureError('native link trace omits a private input')
            self.budget.reserve(64 + 8 * len(joined))
            return tuple(joined)

    def namespace_inventory(self):
        """The NativeTool.data loader edge publishes these same-root observations."""
        self.replay()
        return self.tool.record(self.driver.target, 'loader')
