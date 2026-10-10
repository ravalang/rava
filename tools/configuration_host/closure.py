"""Selected SDK library closure with explicit candidate and architecture evidence."""
from __future__ import annotations
from dataclasses import dataclass
from .bounds import CaptureError
from .inventory import MAX_PATH, path
from .libraries import TapiDependencies, tapi_dependencies

MAX_DEPTH = 64


@dataclass(frozen=True)
class Library:
    path: str
    dependencies: TapiDependencies


@dataclass(frozen=True)
class Requirement:
    parent: int
    target: str
    install_name: str
    candidates: tuple[int, ...]
    providers: tuple[int, ...]


@dataclass(frozen=True)
class SdkClosure:
    seeds: tuple[int, ...]
    files: tuple[Library, ...]
    requirements: tuple[Requirement, ...]
    depth: int


def _candidates(root, install_name):
    """Keep both exact suffix and original namespaces, including absent rows."""
    with root.budget.scratch(24 * MAX_PATH + 2048):
        if not install_name.startswith("/"):
            raise CaptureError("SDK install name must be absolute")
        relative = path(install_name[1:])
        directory, _, name = relative.rpartition("/")
        stub = name[:-6] + ".tbd" if name.endswith(".dylib") else name + ".tbd"
        # Each exact-name query has at most one entry. The Root retains the
        # returned candidate paths; this small tuple borrows those strings.
        rows = []
        for spelling in (stub, name):
            row = root.capture_search(directory, {"file": spelling})
            rows.extend(row["candidates"])
        return tuple(rows)


def _depth(files, requirements, budget):
    """Iterative SCC construction followed by weighted acyclic longest path."""
    count = len(files)
    edges = sum(len(row.candidates) for row in requirements)
    # Flat adjacency indexes, counters, both DFS stacks and SCC/DAG arrays
    # coexist. This logical allowance includes Python integer/list headers.
    with budget.scratch(1024 + 768 * count + 160 * edges):
        budget.compare(16 * (count + edges))
        outgoing, incoming = [0] * count, [0] * count
        for row in requirements:
            outgoing[row.parent] += len(row.candidates)
            for child in row.candidates:
                incoming[child] += 1
        forward_at, reverse_at = [0], [0]
        for value in outgoing:
            forward_at.append(forward_at[-1] + value)
        for value in incoming:
            reverse_at.append(reverse_at[-1] + value)
        forward, reverse = [0] * edges, [0] * edges
        positions = forward_at[:-1]
        reverse_positions = reverse_at[:-1]
        for row in requirements:
            for child in row.candidates:
                forward[positions[row.parent]] = child
                positions[row.parent] += 1
                reverse[reverse_positions[child]] = row.parent
                reverse_positions[child] += 1
        del positions, reverse_positions, outgoing, incoming
        seen, order, stack = bytearray(count), [], []
        for start in range(count):
            if seen[start]:
                continue
            seen[start] = 1
            stack.append((start, forward_at[start]))
            while stack:
                node, at = stack[-1]
                if at == forward_at[node + 1]:
                    order.append(node)
                    stack.pop()
                else:
                    stack[-1] = (node, at + 1)
                    child = forward[at]
                    if not seen[child]:
                        seen[child] = 1
                        stack.append((child, forward_at[child]))
        component, weights, pending = [-1] * count, [], []
        for start in reversed(order):
            if component[start] != -1:
                continue
            current = len(weights)
            weights.append(0)
            component[start] = current
            pending.append(start)
            while pending:
                node = pending.pop()
                weights[current] += 1
                for at in range(reverse_at[node], reverse_at[node + 1]):
                    parent = reverse[at]
                    if component[parent] == -1:
                        component[parent] = current
                        pending.append(parent)
        del seen, order, stack, pending, reverse, reverse_at
        # SCC discovery order is a topological order for the original graph.
        # Keep explicit degrees/ready rows so this invariant is independently
        # checked and parallel edges retain their exact contribution.
        degrees = [0] * len(weights)
        members = [0] * len(weights)
        for value in component:
            members[value] += 1
        member_at = [0]
        for value in members:
            member_at.append(member_at[-1] + value)
        positions, member_nodes = member_at[:-1], [0] * count
        for node, value in enumerate(component):
            member_nodes[positions[value]] = node
            positions[value] += 1
            for at in range(forward_at[node], forward_at[node + 1]):
                child = component[forward[at]]
                if value != child:
                    degrees[child] += 1
        del positions, members
        ready = [index for index, value in enumerate(degrees) if value == 0]
        depth, cursor = weights.copy(), 0
        while cursor < len(ready):
            current = ready[cursor]
            cursor += 1
            if depth[current] > MAX_DEPTH:
                raise CaptureError("SDK dependency depth exceeds 64 files")
            for member in range(member_at[current], member_at[current + 1]):
                node = member_nodes[member]
                for at in range(forward_at[node], forward_at[node + 1]):
                    child = component[forward[at]]
                    if child != current:
                        depth[child] = max(depth[child], depth[current] + weights[child])
                        degrees[child] -= 1
                        if degrees[child] == 0:
                            ready.append(child)
        if cursor != len(weights):
            raise CaptureError("SDK component graph is inconsistent")
        return max(depth, default=0)


def sdk_closure(root, selected_targets, seeds, normalize):
    """Capture a closure; normalize owns the retained tool/output evidence.

    The provider receives a captured canonical relative path and returns bounded
    normalized TAPI bytes. Its production implementation uses the selected tool
    and the common probe ledger. A provider failure aborts the capture.
    """
    budget = root.budget
    if not 1 <= len(seeds) <= budget.limits.records:
        raise CaptureError("SDK closure requires bounded explicit seeds")
    budget.reserve(256)
    files, known, requirements, selected = [], {}, [], []
    scratch = 0

    def describe(name):
        nonlocal scratch
        row = root.capture_file(name)
        canonical = row["path"]
        budget.compare(len(canonical.encode()))
        if canonical in known:
            return known[canonical]
        budget.record(256 + 6 * len(canonical.encode()))
        budget.reserve(128)
        scratch += 128
        # Verify continuity around the external normalization operation too.
        raw = normalize(canonical)
        root.capture_file(canonical)
        dependencies = tapi_dependencies(raw, selected_targets, budget)
        index = len(files)
        files.append(Library(canonical, dependencies))
        known[canonical] = index
        return index

    for name in seeds:
        budget.record(32)
        budget.reserve(16)
        scratch += 16
        selected.append(describe(name))
    current = 0
    while current < len(files):
        for target, install_name in files[current].dependencies.reexported:
            # The source pair is retained by the file descriptor. Reserve the
            # complete two-candidate row and temporary tuple before discovery.
            budget.record(320)
            budget.reserve(128)
            scratch += 128
            candidates = []
            for name in _candidates(root, install_name):
                child = describe(name)
                if child not in candidates:
                    candidates.append(child)
            providers = []
            for child in candidates:
                for pair in files[child].dependencies.provided:
                    budget.compare(sum(len(value.encode()) for value in pair))
                    if pair == (target, install_name):
                        providers.append(child)
                        break
            if not candidates:
                for pair in files[current].dependencies.provided:
                    budget.compare(sum(len(value.encode()) for value in pair))
                    if pair == (target, install_name):
                        providers.append(current)
                        break
            if not providers:
                raise CaptureError("SDK dependency has no candidate for its target and install name")
            requirements.append(Requirement(current, target, install_name,
                                            tuple(candidates), tuple(providers)))
            del candidates, providers
        current += 1
    depth = _depth(files, requirements, budget)
    budget.reserve(192 + 8 * (len(selected) + len(files) + len(requirements)))
    result = SdkClosure(tuple(selected), tuple(files), tuple(requirements), depth)
    del files, known, requirements, selected
    budget.release(scratch)
    return result
