"""Bounded per-executable Mach-O resolution over captured image identities."""
from dataclasses import dataclass
from .bounds import CaptureError
from .closure import _depth
from .inventory import MAX_PATH

MAX_IMAGES = 4096
MAX_EDGES = 32768


@dataclass(frozen=True)
class Image:
    path: str
    cached: bool
    info: object


@dataclass(frozen=True)
class Resolution:
    parent: int
    requested: str
    attempted: tuple[str, ...]
    candidates: tuple[int, ...]


@dataclass(frozen=True)
class Context:
    trace: object
    files: tuple[int, ...]
    resolutions: tuple[Resolution, ...]
    supplemental: tuple[int, ...]


@dataclass(frozen=True)
class PhysicalEdge:
    parent: int
    candidates: tuple[int, ...]


class ImageGraph:
    """The selector captures files/cache identities and every absent candidate."""
    def __init__(self, budget, select):
        self.budget, self.select = budget, select
        budget.record(1024)
        self.files, self.known, self.contexts = [], {}, []
        self.resolutions = {}
        self.cache_edges = {}
        self.edge_count = 0

    def _node(self, candidate):
        image = self.select(candidate)
        if image is None:
            return None
        known = self.known.get(image.path)
        if known is not None:
            if self.files[known] != image:
                raise CaptureError('Mach-O image identity changed between contexts')
            return known
        if len(self.files) == MAX_IMAGES:
            raise CaptureError('Mach-O logical image limit exceeded')
        self.budget.record(512 + 6 * len(image.path.encode()))
        index = len(self.files)
        self.files.append(image)
        self.known[image.path] = index
        return index

    @staticmethod
    def _expand(value, owner, executable):
        if value.startswith('/'):
            result = value
        elif value.startswith('@loader_path/'):
            result = owner.rsplit('/', 1)[0] + value[len('@loader_path'):]
        elif value.startswith('@executable_path/'):
            result = executable.rsplit('/', 1)[0] + value[len('@executable_path'):]
        else:
            raise CaptureError('Mach-O runpath requires an absolute or loader-relative base')
        if len(result.encode()) > MAX_PATH:
            raise CaptureError('expanded Mach-O load path exceeds its bound')
        return result

    def context(self, trace, allowed, supplemental=()):
        with self.budget.scratch(16 * MAX_PATH + 1024):
            return self._context(trace, allowed, supplemental)

    def _context(self, trace, allowed, supplemental):
        if not trace.images or trace.images[0].path not in allowed:
            raise CaptureError('Mach-O process executable differs from selected invocation')
        for context in self.contexts:
            self.budget.compare(64 + sum(len(i.path.encode()) + 36 for i in trace.images))
            if context.trace == trace and tuple(self.files[i].path for i in context.supplemental) == tuple(supplemental):
                return context
        self.budget.record(512 + 128 * len(trace.images))
        mapped, selected = {}, []
        for loaded in trace.images:
            node = self._node(loaded.path)
            if node is None:
                raise CaptureError('traced Mach-O image is absent from captured inputs')
            image = self.files[node]
            if image.path != loaded.path or image.info.uuid != loaded.uuid:
                raise CaptureError('Mach-O trace pathname or UUID differs from captured image')
            mapped[image.path] = node
            selected.append(node)
        executable = self.files[selected[0]].path
        # A process loads an image once. The first loader chain supplies inherited
        # RPATHs; traversal order follows the image's declared dependency order.
        self.budget.record(128 + 128 * (len(supplemental) + len(selected)))
        declared = []
        for name in supplemental:
            node = self._node(name)
            if node is None:
                raise CaptureError('supplemental Mach-O root is absent')
            declared.append(node)
        pending, visited, resolutions = [(node, ()) for node in reversed((*selected, *declared))], set(), []
        self.budget.reserve(128)
        while pending:
            parent, inherited = pending.pop()
            if parent in visited:
                continue
            self.budget.record(128)
            visited.add(parent)
            image = self.files[parent]
            self.budget.compare(64 + len(image.path.encode()))
            self.budget.reserve(128 + 16 * (len(image.info.rpaths) + len(inherited)))
            runpaths = tuple((image.path, value) for value in image.info.rpaths) + inherited
            children = []
            for dependency in image.info.dependencies:
                self.budget.compare(64 + len(dependency.path.encode()))
                lazy = any(a in ('lazy-load', 'weak-lazy-load') for a in dependency.attributes)
                weak = any(a in ('weak-link', 'weak-lazy-load') for a in dependency.attributes)
                prior = None
                if image.cached and dependency.path.startswith('/'):
                    self.budget.compare(64 + len(dependency.path.encode()))
                    prior = self.cache_edges.get((parent, dependency.path))
                if prior is not None:
                    child = prior.candidates[0]
                    if image.path in mapped and not lazy and self.files[child].path not in mapped:
                        raise CaptureError('eager Mach-O dependency is absent from its executable context')
                    self.budget.reserve(128 + 8 * len(runpaths) + 32)
                    children.append((child, runpaths))
                    resolutions.append(prior)
                    continue
                charge = 256
                self.budget.reserve(charge)
                attempts, child = [], None
                if dependency.path.startswith('@rpath/'):
                    candidates = ((self._expand(base, owner, executable).rstrip('/') + '/' + dependency.path[len('@rpath/'):])
                                  for owner, base in runpaths)
                else:
                    candidates = (self._expand(dependency.path, image.path, executable),)
                for candidate in candidates:
                    if len(candidate.encode()) > MAX_PATH:
                        raise CaptureError('expanded Mach-O load path exceeds its bound')
                    amount = 128 + 6 * len(candidate.encode())
                    self.budget.reserve(amount)
                    charge += amount
                    self.budget.compare(64 + len(candidate.encode()))
                    attempts.append(candidate)
                    child = self._node(candidate)
                    if child is not None:
                        break
                if child is None and not weak:
                    raise CaptureError('required Mach-O dependency has no captured candidate')
                if child is not None:
                    selected_path = self.files[child].path
                    if image.path in mapped and not lazy and selected_path not in mapped:
                        raise CaptureError('eager Mach-O dependency is absent from its executable context')
                    self.budget.reserve(128 + 8 * len(runpaths))
                    children.append((child, runpaths))
                amount = 256 + 8 * len(attempts)
                self.budget.reserve(amount)
                charge += amount
                self.budget.compare(128 + len(dependency.path.encode()) +
                                    sum(64 + len(value.encode()) for value in attempts))
                row = Resolution(parent, dependency.path, tuple(attempts), () if child is None else (child,))
                del attempts, candidates
                candidate = None
                prior = self.resolutions.get(row)
                if prior is None:
                    if self.edge_count == MAX_EDGES:
                        raise CaptureError('Mach-O logical dependency edge limit exceeded')
                    self.budget.record(0)
                    for _ in row.attempted:
                        self.budget.record(0)
                    self.resolutions[row] = row
                    self.edge_count += 1
                else:
                    row = prior
                    self.budget.release(charge)
                if (image.cached and child is not None and self.files[child].cached
                        and dependency.path.startswith('/')
                        and row.attempted == (self.files[child].path,)
                        and dependency.path == self.files[child].path):
                    self.budget.reserve(128)
                    self.cache_edges[(parent, dependency.path)] = row
                # The mutable context vector and final tuple coexist briefly.
                self.budget.reserve(32)
                resolutions.append(row)
            pending.extend(reversed(children))
        result = Context(trace, tuple(selected), tuple(resolutions), tuple(declared))
        self.budget.reserve(128 + 8 * (len(selected) + len(resolutions) + len(declared)))
        self.contexts.append(result)
        self.depth()
        return result

    def depth(self):
        # One complete, UUID-bound shared-cache family is one physical input.
        # Each logical image and edge remains retained in the per-process graph.
        count = len(self.files)
        edges = sum(len(c.resolutions) for c in self.contexts)
        with self.budget.scratch(1024 + 160 * count + 160 * edges):
            physical, keys, mapping = [], {}, []
            for image in self.files:
                key = None if image.cached else image.path
                if key not in keys:
                    keys[key] = len(physical)
                    physical.append(key)
                mapping.append(keys[key])
            requirements = [PhysicalEdge(mapping[r.parent], tuple(mapping[i] for i in r.candidates))
                            for c in self.contexts for r in c.resolutions]
            return _depth(physical, requirements, self.budget)
