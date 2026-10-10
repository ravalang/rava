"""Per-stage commands borrow one complete selected Apple host closure."""
from .bounds import CaptureError
from .inventory import MAX_PATH
from .macos_link import LinkInputs

MAX_STAGES = 8
STAGE_BYTES = 2048
COMPARE_BYTES = 16 * MAX_PATH + 4096


def equal(left, right, budget):
    """Compare admitted profile records without encoding or copying their trees."""
    visits = 0
    def walk(a, b, depth):
        nonlocal visits
        visits += 1
        if depth > 16 or visits > 65_536:
            raise CaptureError('stage settings comparison exceeds its structural bound')
        budget.compare(1)
        if type(a) is not type(b):
            return False
        if type(a) is dict:
            if len(a) != len(b): return False
            for key, value in a.items():
                if type(key) is not str or len(key) > MAX_PATH:
                    raise CaptureError('stage settings key exceeds its bound')
                budget.compare(len(key.encode()))
                if key not in b or not walk(value, b[key], depth + 1): return False
            return True
        if type(a) in (list, tuple):
            if len(a) != len(b): return False
            return all(walk(x, y, depth + 1) for x, y in zip(a, b))
        if type(a) is str:
            if len(a) > MAX_PATH or len(b) > MAX_PATH:
                raise CaptureError('stage settings text exceeds its bound')
            budget.compare(len(a.encode()) + len(b.encode()))
            return a == b
        if type(a) in (int, bool, type(None)):
            return a == b
        # Inventory references retain the already selected Root object.
        return a is b
    return walk(left, right, 0)


def local_paths(driver):
    for key in ('source', 'object', 'output'):
        yield driver.slots[key]
    for key in ('home', 'temporary', 'tools'):
        yield driver.private[key]


def overlap(a, b):
    return a == b or a.startswith(b.rstrip('/') + '/') or b.startswith(a.rstrip('/') + '/')


def bind(owner, captured):
    driver = captured.driver
    with owner.budget.scratch(COMPARE_BYTES):
        for stage in owner.stages:
            if stage.driver is driver:
                if stage.captured is captured:
                    return stage
                if stage is owner.stages[0] and stage.captured is None:
                    stage.captured = captured
                    return stage
                raise CaptureError('stage Driver already has a different captured plan')
        baseline = owner.stages[0].captured
        if baseline is None:
            raise CaptureError('stage binding requires the initial captured Driver first')
        if len(owner.stages) >= MAX_STAGES:
            raise CaptureError('Apple qualification stage count exceeds its bound')
        original = baseline.driver
        if (driver.probes is not original.probes or driver.probes.budget is not owner.budget
                or any(getattr(driver, key) is not getattr(original, key)
                       for key in ('tool', 'sdk', 'resource'))
                or len(driver.bindings) != len(original.bindings)
                or any(a.root is not b.root or a.role != b.role
                       for a, b in zip(driver.bindings, original.bindings))
                or any(getattr(driver, key) != getattr(original, key)
                       for key in ('entry', 'linker', 'target', 'profile'))):
            raise CaptureError('Apple stage host authority differs from the captured closure')
        for key in ('settings', 'sdk_seeds', 'link_seeds'):
            if not equal(getattr(captured, key), getattr(baseline, key), owner.budget):
                raise CaptureError('Apple stage settings or closure seeds differ')
        for stage in owner.stages:
            for a in local_paths(driver):
                for b in local_paths(stage.driver):
                    owner.budget.compare(len(a.encode()) + len(b.encode()))
                    if overlap(a, b):
                        raise CaptureError('Apple qualification stages require disjoint private paths')
        owner._verify()
        result = MacStage(owner, driver, captured)
        owner.stages.append(result)
        return result


class MacStage:
    def __init__(self, owner, driver, captured=None):
        owner.budget.record(STAGE_BYTES)
        self.owner, self.driver, self.captured = owner, driver, captured
        self.link_inputs = None

    def _run(self, arguments, traced=False):
        return self.owner._run(arguments, traced, stage=self)

    def executable(self, arguments, helpers=(), supplemental=(), *, replay=False):
        owner = self.owner
        allowed = (arguments[0], *helpers)
        for entry in allowed:
            image = owner.inputs.select(entry)
            if image is None or image.cached:
                raise CaptureError('selected Apple invocation requires a physical executable')
            root = owner.inputs.generated.get(entry, owner.tool)
            relative = entry[len(root.canonical.rstrip('/')) + 1:]
            if not root.files[relative]['executable'] or image.path != entry:
                raise CaptureError('selected Apple invocation differs from captured executable entry')
        result = self._run(arguments, True)
        trace = owner.observations.retain(result.stderr)
        for process in trace:
            owner.graph.context(process, allowed, supplemental)
        if replay:
            owner.budget.record(256 + 8 * len(allowed) + 8 * len(arguments))
            owner.invocations.append((self, tuple(arguments), tuple(helpers), trace))
        return result

    def program(self, root):
        output = self.driver.slots['output']
        self.owner.inputs.generated_file(root, output)
        return self.executable((output,))

    def bind_link_inputs(self, object_root, runtime_root):
        if self.link_inputs is not None:
            raise CaptureError('Apple link inputs are already bound')
        self.link_inputs = LinkInputs(self.driver, object_root, runtime_root)

    def link_trace(self, raw, *, require_runtime=True):
        if self.link_inputs is None:
            raise CaptureError('Apple link inputs must be bound before linking')
        return self.link_inputs.trace(raw, require_runtime=require_runtime)
