"""Five fixed Rava stages retain their selected GNU/ELF execution contexts."""
from dataclasses import dataclass
import os

from .bounds import CaptureError
from .driver import Driver
from .inventory import MAX_PATH
from .linux import LinuxClosure
from .macos_stage import equal, overlap
from .qualification_cases import clean, read_case
from .qualification_common import STAGES, Completed, Placeholder, hostile_environment


@dataclass(frozen=True)
class LinkTrace:
    rows: tuple
    runtime_observed: bool


class LinuxQualification:
    """Stage-owned closures share pinned host inputs and one admission ledger."""
    def __init__(self, inputs, fixtures, roots, bindings, tool, sdk, resource, entries, profile):
        budget = inputs.budget
        if (set(roots) != {key for key, _ in STAGES}
                or set(entries) != {'cc', 'ld', 'inspector', 'loader'}
                or fixtures.budget is not budget
                or any(root.budget is not budget for root in roots.values())):
            raise CaptureError('Linux qualification needs its exact fixed stages and shared inputs')
        with budget.scratch(32 * MAX_PATH + 8192):
            if not any(ord(character) > 127 for character in roots['relocation'].canonical):
                raise CaptureError('relocation qualification requires a Unicode stage pathname')
            for index, (key, _) in enumerate(STAGES):
                for earlier, _ in STAGES[:index]:
                    if overlap(roots[key].canonical, roots[earlier].canonical):
                        raise CaptureError('Linux qualification roots must be disjoint')
            budget.record(32 * 1024 + 48 * sum(len(root.canonical.encode()) for root in roots.values()))
            self.inputs, self.fixtures, self.roots = inputs, fixtures, roots
            self.bindings, self.tool, self.sdk, self.resource = bindings, tool, sdk, resource
            self.entries, self.profile, self.budget = entries, profile, budget
            self.closures, self.captures, self.results = [], [], []
            self.settled = False

    def _verify(self):
        self.inputs.verify()
        self.fixtures.verify(False)
        for root in self.roots.values():
            root.verify(False)
        for closure in self.closures:
            closure._verify()

    def _driver(self, root):
        private = {name: root.canonical.rstrip('/') + '/' + name for name in ('home', 'temporary', 'tools')}
        for name in private:
            os.mkdir(name, 0o700, dir_fd=root.fd)
        slots = {name: root.canonical.rstrip('/') + '/' + leaf for name, leaf in
                 (('source', 'module.ll'), ('object', 'module.o'), ('output', 'program'))}
        slots['runtime'] = self.inputs.release.canonical.rstrip('/') + '/bin/librava_runtime.a'
        return Driver(self.bindings, self.tool, self.entries['cc'], self.sdk, self.resource,
                      'aarch64-unknown-linux-gnu', self.profile, slots, private, self.inputs.probes,
                      linker=self.entries['ld'])

    def _bind(self, capture):
        if self.captures:
            baseline = self.captures[0]
            a, b = capture.driver, baseline.driver
            if (a.probes is not b.probes
                    or any(getattr(a, key) is not getattr(b, key) for key in ('tool', 'sdk', 'resource'))
                    or len(a.bindings) != len(b.bindings)
                    or any(x.root is not y.root or x.role != y.role for x,y in zip(a.bindings,b.bindings))
                    or any(getattr(a, key) != getattr(b, key) for key in ('entry','linker','target','profile'))):
                raise CaptureError('Linux stage host authority differs from the selected baseline')
            for key in ('settings', 'sdk_seeds', 'link_seeds'):
                if not equal(getattr(capture,key),getattr(baseline,key),self.budget):
                    raise CaptureError('Linux stage settings or closure seeds differ')
        self.captures.append(capture)
        closure = LinuxClosure(capture.driver, self.entries['inspector'], self.entries['loader'])
        self.closures.append(closure)
        closure.tools().link_inputs(capture)
        return closure

    def _run(self, driver, arguments):
        self._verify()
        try:
            return self.inputs.probes.run(arguments, driver.environment).require_success()
        finally:
            self._verify()

    def _stage(self, key, case_name):
        root = self.roots[key]
        self._verify()
        driver = self._driver(root)
        case = read_case(self.fixtures, case_name)
        prepared = self.inputs.prepare(case, root, driver.environment)
        placeholder = Placeholder(root)
        try:
            capture = driver.capture()
            closure = self._bind(capture)
            placeholder.remove()
            compile_args, link_args = driver._argv()
            compiled = clean(self._run(driver,compile_args), 'native compile', b'')
            obj = root.capture_file('module.o')
            runtime = self.inputs.release.capture_file('bin/librava_runtime.a')
            if (driver.slots['object'] != root.canonical.rstrip('/') + '/' + obj['path']
                    or driver.slots['runtime'] != self.inputs.release.canonical.rstrip('/') + '/' + runtime['path']):
                raise CaptureError('Linux private link inputs differ from their captured slots')
            self._verify()
            expanded = driver._expand(link_args)
            command = capture.settings['driver_commands'][1]['commands'][0]
            if len(expanded) != 1 or not equal(driver._mapped(expanded[0]), command, self.budget):
                raise CaptureError('actual object changed the captured link expansion')
            linked = self._run(driver,(*link_args, '-Wl,-t'))
            if linked.stderr:
                raise CaptureError('native link returned unexpected diagnostic output')
            rows = closure.link_trace(linked.stdout)
            self.budget.record(128)
            link_inputs = LinkTrace(rows, True)
            output = root.capture_file('program')
            if not output['executable']:
                raise CaptureError('native qualification output requires an executable file')
            closure.executable(root, 'program', dependency_root=self.tool)
            native = clean(self._run(driver,(driver.slots['output'],)), 'native program', case.expected)
            prepared.native_result(native)
            self._verify()
            result = Completed(key,prepared,closure,compiled,linked,link_inputs,native)
            self.results.append(result)
            return result
        finally:
            placeholder.close()

    def run(self):
        if self.results or self.closures or self.captures:
            raise CaptureError('Linux qualification already started')
        for key,case in STAGES:
            if key == 'environment':
                with hostile_environment(self.budget):
                    self._stage(key,case)
            else:
                self._stage(key,case)
        for closure in self.closures:
            closure.replay()
        self.namespace = self.closures[0].namespace_inventory()
        roots = (self.tool,self.sdk,self.resource,self.inputs.release,self.inputs.helper,
                 self.inputs.standard,self.fixtures,*self.roots.values())
        for index,root in enumerate(roots):
            if not any(root is earlier for earlier in roots[:index]):
                root.verify(True)
        self._verify()
        for closure in self.closures:
            closure.replay()
        self.settled = True
        return self
