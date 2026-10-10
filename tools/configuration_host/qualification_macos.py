"""Five fixed Rava stages share one observed Apple tool and SDK closure."""
import os

from .bounds import CaptureError
from .closure import sdk_closure
from .driver import Driver
from .inventory import MAX_PATH
from .macos import MacClosure
from .macos_stage import equal, overlap
from .qualification_cases import read_case
from .qualification_common import HOSTILE, STAGES, Completed, Placeholder, hostile_environment



class MacQualification:
    """Caller-owned Roots and paired inputs remain live through final settlement."""
    def __init__(self, inputs, fixtures, roots, bindings, tool, sdk, resource,
                 entries, cache, profile):
        budget = inputs.budget
        if (set(roots) != {key for key, _ in STAGES}
                or set(entries) != {'cc', 'ld', 'tapi', 'inspector', 'lto'}
                or fixtures.budget is not budget
                or any(root.budget is not budget for root in roots.values())):
            raise CaptureError('macOS qualification needs its exact fixed stages and shared inputs')
        with budget.scratch(32 * MAX_PATH + 8192):
            if not any(ord(character) > 127 for character in roots['relocation'].canonical):
                raise CaptureError('relocation qualification requires a Unicode stage pathname')
            for index, (key, _) in enumerate(STAGES):
                for earlier, _ in STAGES[:index]:
                    if overlap(roots[key].canonical, roots[earlier].canonical):
                        raise CaptureError('macOS qualification roots must be disjoint')
            # Fixed five stages, copied slot/private paths, result tables, parent
            # environment restoration and placeholder descriptors coexist here.
            budget.record(32 * 1024 + 48 * sum(len(root.canonical.encode()) for root in roots.values()))
            self.inputs, self.fixtures, self.roots = inputs, fixtures, roots
            self.bindings, self.tool, self.sdk, self.resource = bindings, tool, sdk, resource
            self.entries, self.cache, self.profile = entries, cache, profile
            self.budget, self.closure = budget, None
            self.results, self.stubs = [], None
            self.settled = False

    def _verify(self):
        self.inputs.verify()
        self.fixtures.verify(False)
        for root in self.roots.values():
            root.verify(False)
        if self.closure is not None:
            self.closure._verify()

    def _driver(self, root):
        private = {name: root.canonical.rstrip('/') + '/' + name for name in ('home', 'temporary', 'tools')}
        for name in private:
            os.mkdir(name, 0o700, dir_fd=root.fd)
        slots = {name: root.canonical.rstrip('/') + '/' + leaf for name, leaf in
                 (('source', 'module.ll'), ('object', 'module.o'), ('output', 'program'))}
        slots['runtime'] = self.inputs.release.canonical.rstrip('/') + '/bin/librava_runtime.a'
        return Driver(self.bindings, self.tool, self.entries['cc'], self.sdk, self.resource,
                      'aarch64-apple-darwin', self.profile, slots, private, self.inputs.probes)

    def _stage(self, key, case_name):
        root = self.roots[key]
        self._verify()
        driver = self._driver(root)
        case = read_case(self.fixtures, case_name)
        prepared = self.inputs.prepare(case, root, driver.environment)
        placeholder = Placeholder(root)
        try:
            capture = driver.capture()
            if self.closure is None:
                self.closure = MacClosure(driver, self.entries['inspector'], self.entries['ld'],
                                          self.entries['tapi'], self.entries['lto'], self.cache).tools()
                stage = self.closure.stage(capture)
                def normalize(name):
                    return stage.executable(('/' + self.entries['tapi'], 'archive', '--merge',
                                             self.sdk.canonical + '/' + name, '-o', '-'), replay=True).stdout
                self.stubs = sdk_closure(self.sdk, ('arm64-macos', 'arm64e-macos'),
                                         capture.sdk_seeds, normalize)
            else:
                stage = self.closure.stage(capture)
            placeholder.remove()
            command = capture.settings['driver_commands'][1]['commands'][0]
            frameworks = any(argument.get('prefixed_directory', argument.get('inventory_directory', {}))
                             .get('role') == 'framework-search' for argument in command['arguments'])
            compile_args, link_args = driver._argv(frameworks)
            self._verify()
            compiled = stage.executable(compile_args)
            if compiled.stdout:
                raise CaptureError('native compile emitted unexpected standard output')
            stage.bind_link_inputs(root, self.inputs.release)
            self._verify()
            expanded = driver._expand(link_args)
            if len(expanded) != 1 or not equal(driver._mapped(expanded[0]), command, self.budget):
                raise CaptureError('actual object changed the captured link expansion')
            self._verify()
            linked = stage.executable((*link_args, '-Wl,-t'), helpers=('/' + self.entries['ld'],))
            link_inputs = stage.link_trace(linked.stdout, require_runtime=True)
            native = prepared.native_result(stage.program(root))
            self._verify()
            result = Completed(key, prepared, stage, compiled, linked, link_inputs, native)
            self.results.append(result)
            return result
        finally:
            placeholder.close()

    def run(self):
        if self.results or self.closure is not None:
            raise CaptureError('macOS qualification already started')
        for key, case in STAGES:
            if key == 'environment':
                with hostile_environment(self.budget):
                    self._stage(key, case)
            else:
                self._stage(key, case)
        self.closure.replay()
        self.namespace = self.closure.namespace_inventory()
        self.prerequisite_names = self.closure.prerequisite_names()
        # Hash each physical Root once. The selected tool Root owns the complete
        # shared-cache family; repeated stage checks have retained its revisions.
        roots = (self.tool, self.sdk, self.resource, self.inputs.release, self.inputs.helper,
                 self.inputs.standard, self.fixtures, *self.roots.values())
        for index, root in enumerate(roots):
            if not any(root is earlier for earlier in roots[:index]):
                root.verify(True)
        self._verify()
        self.closure.inputs.replay()
        self.settled = True
        return self
