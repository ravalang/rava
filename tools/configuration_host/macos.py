"""Selected Apple executable contexts and their complete captured input closure."""
from .bounds import CaptureError
from .inventory import MAX_PATH, path
from .linux_paths import resolve_absolute
from .macho import inspect
from .macos_graph import Image, ImageGraph
from .macos_observations import Observations
from .macos_stage import MacStage, bind


class ImageInputs:
    """Resolve cached and physical identities under one explicit root authority."""
    def __init__(self, root, cache, describe, physical=()):
        if cache.root is not root or cache.budget is not root.budget:
            raise CaptureError('Mach-O input and cache require the same root and ledger')
        self.root, self.cache, self.describe, self.budget = root, cache, describe, root.budget
        self.budget.record(512 + 16 * len(physical))
        self.physical = tuple(physical)
        self.images, self.absences, self.cache_names = {}, set(), {}
        self.generated = {}

    def select(self, absolute):
        with self.budget.scratch(16 * MAX_PATH + 1024):
            return self._select(absolute)

    def _select(self, absolute):
        if not isinstance(absolute, str) or not absolute.startswith('/') or len(absolute.encode()) > MAX_PATH:
            raise CaptureError('Mach-O input requires a bounded absolute path')
        # Cached install names need no physical placeholder. Relative load paths
        # resolve each physical alias before subsequent parent components.
        selected = None if absolute in self.physical else self.cache.canonical(absolute)
        cached = selected is not None
        selected = selected or absolute
        if cached:
            self._cache_name(absolute, selected)
        if not cached:
            root = self.generated.get(absolute, self.root)
            relative, kind = resolve_absolute(root, absolute, allow_missing=True)
            selected = root.canonical.rstrip('/') + '/' + relative
            canonical = None if selected in self.physical else self.cache.canonical(selected)
            cached = canonical is not None
            if cached:
                self._cache_name(selected, canonical)
                selected = canonical
            if not cached and kind == 'absent':
                if absolute in self.generated:
                    raise CaptureError('selected generated Mach-O file is absent')
                directory, _, name = relative.rpartition('/')
                row = self.root.capture_search(directory, {'file': name})
                if row['candidates']:
                    raise CaptureError('absent Mach-O input appeared during capture')
                if selected not in self.absences:
                    self.budget.record(128 + 6 * len(selected.encode()))
                    self.absences.add(selected)
                return None
            if not cached:
                if kind != 'file':
                    raise CaptureError('Mach-O input requires a regular file')
                root.capture_file(relative)
        path(selected[1:])
        prior = self.images.get(selected)
        if prior is not None:
            if prior.cached != cached:
                raise CaptureError('Mach-O image cache membership changed')
            return prior
        self.budget.record(256 + 6 * len(selected.encode()))
        info = self.describe(selected)
        if info.path != selected:
            raise CaptureError('Mach-O inspector pathname differs from selected input')
        if selected not in self.physical and (self.cache.canonical(selected) == selected) != cached:
            raise CaptureError('Mach-O image cache membership changed during inspection')
        result = Image(selected, cached, info)
        self.images[selected] = result
        return result

    def generated_file(self, root, absolute):
        if root.budget is not self.budget or absolute.rsplit('/', 1)[0] != root.canonical:
            raise CaptureError('generated Mach-O root requires its selected parent and shared ledger')
        if absolute in self.generated and self.generated[absolute] is not root:
            raise CaptureError('generated Mach-O root identity changed')
        if absolute not in self.generated:
            self.budget.record(256 + 6 * len(absolute.encode()))
            self.generated[absolute] = root

    def _cache_name(self, requested, canonical):
        if requested in self.cache_names:
            if self.cache_names[requested] != canonical:
                raise CaptureError('shared-cache canonical image mapping changed')
        else:
            self.budget.record(256 + 6 * (len(requested.encode()) + len(canonical.encode())))
            self.cache_names[requested] = canonical

    def replay(self):
        self.root.verify(False)
        for root in self.generated.values():
            root.verify(False)
        self.cache.verify()
        for image in self.images.values():
            if image.path not in self.physical and (self.cache.canonical(image.path) == image.path) != image.cached:
                raise CaptureError('Mach-O image cache membership changed before publication')
        for requested, canonical in self.cache_names.items():
            if self.cache.canonical(requested) != canonical:
                raise CaptureError('shared-cache canonical image mapping changed before publication')
        for name in self.absences:
            if self.cache.membership(name):
                raise CaptureError('absent Mach-O input entered the shared cache')
        self.cache.verify()


class MacClosure:
    def __init__(self, driver, inspector, linker, tapi, lto, cache):
        self.driver, self.tool, self.sdk = driver, driver.tool, driver.sdk
        self.probes, self.budget, self.cache = driver.probes, driver.probes.budget, cache
        if driver.target != 'aarch64-apple-darwin' or self.tool.canonical != '/':
            raise CaptureError('macOS closure requires the selected driver and filesystem root')
        if cache.root is not self.tool or cache.budget is not self.budget:
            raise CaptureError('macOS closure requires the selected cache and shared ledger')
        for entry in (inspector, linker, tapi):
            path(entry)
            if not self.tool.files.get(entry, {}).get('executable'):
                raise CaptureError('Apple inspector/linker/TAPI require captured executable entries')
        path(lto)
        self.tool.capture_file(lto)
        self.inspector, self.linker, self.tapi, self.lto = inspector, linker, tapi, lto
        self.budget.record(2048)
        entries = (driver.entry, inspector, linker, tapi, lto)
        self.budget.record(512 + sum(128 + 6 * (len(p.encode()) + 1) for p in entries))
        physical = tuple('/' + p for p in entries) + ('/usr/lib/dyld',)
        self.inputs = ImageInputs(self.tool, cache, self._describe, physical)
        self.graph = ImageGraph(self.budget, self.inputs.select)
        self.observations = Observations(self.budget)
        self.invocations = []
        self.stages = [MacStage(self, driver)]

    def stage(self, captured_driver):
        return bind(self, captured_driver)

    def _verify(self):
        for stage in self.stages:
            stage.driver._verify()
            if stage.link_inputs is not None:
                stage.link_inputs.verify()
        for root in self.inputs.generated.values():
            root.verify(False)
        self.cache.verify()

    def _run(self, arguments, traced=False, *, stage=None):
        self._verify()
        try:
            environment = dict((stage or self.stages[0]).driver.environment)
            if traced:
                environment.update(DYLD_PRINT_LIBRARIES='1', DYLD_PRINT_RPATHS='1')
            return self.probes.run(arguments, environment).require_success()
        finally:
            self._verify()

    def _describe(self, absolute):
        architecture = 'arm64e' if absolute == '/usr/lib/dyld' or absolute not in self.inputs.physical and self.cache.membership(absolute) else 'arm64'
        result = self._run(('/' + self.inspector, '-arch', architecture,
                            '-platform', '-linked_dylibs', '-uuid', '-rpaths', absolute))
        if result.stderr:
            raise CaptureError('Mach-O inspector returned unexpected diagnostics')
        return inspect(result.stdout, self.budget, absolute)

    def executable(self, arguments, helpers=(), supplemental=(), *, replay=False):
        return self.stages[0].executable(arguments, helpers, supplemental, replay=replay)

    def tools(self):
        for entry, args in ((self.driver.entry, ('--version',)),
                            (self.linker, ('-v',)), (self.tapi, ('--version',)),
                            (self.inspector, ('-arch', 'arm64', '-uuid', '/' + self.driver.entry))):
            supplemental = ('/' + self.lto, '/usr/lib/dyld') if entry == self.driver.entry else ()
            self.executable(('/' + entry, *args), supplemental=supplemental, replay=True)
        return self

    def program(self, root):
        return self.stages[0].program(root)

    def bind_link_inputs(self, object_root, runtime_root):
        return self.stages[0].bind_link_inputs(object_root, runtime_root)

    def link_trace(self, raw, *, require_runtime=True):
        return self.stages[0].link_trace(raw, require_runtime=require_runtime)

    def replay(self):
        self.inputs.replay()
        for stage, arguments, _, trace in self.invocations:
            result = stage._run(arguments, True)
            self.observations.compare(result.stderr, trace)
        self.inputs.replay()

    def namespace_inventory(self):
        self.inputs.replay()
        value = self.tool.record(self.driver.target, 'loader')
        queries = self.cache.searches()
        self.budget.reserve(256 + 32 * (len(value['searches']) + len(queries)))
        value['searches'] = sorted((*value['searches'], *queries),
                                  key=lambda row: (row['directory'], next(iter(row['query'].items()))))
        return value

    def prerequisite_names(self):
        self.budget.reserve(256 + 32 * (len(self.inputs.images) + len(self.inputs.cache_names)) + 32 * len(self.inputs.absences))
        return (tuple(sorted(set(self.inputs.cache_names) | {name for name, image in self.inputs.images.items() if image.cached})),
                tuple(sorted(self.inputs.absences)))
