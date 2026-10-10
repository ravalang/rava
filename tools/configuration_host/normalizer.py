"""Normalize one already captured SDK stub with the explicitly captured TAPI."""
from .bounds import CaptureError
from .inventory import MAX_PATH, path


class TapiNormalizer:
    def __init__(self, tool_root, entry, dependency_roots, sdk_root, probes):
        budget = probes.budget
        if not 0 <= len(dependency_roots) <= 64:
            raise CaptureError("normalizer dependency-root count exceeded")
        if tool_root.budget is not budget or sdk_root.budget is not budget or any(
                root.budget is not budget for root in dependency_roots):
            raise CaptureError("normalizer inputs require one shared capture ledger")
        with budget.scratch(12 * MAX_PATH + 4096):
            path(entry)
            captured = tool_root.files.get(entry)
            if captured is None or not captured["executable"]:
                raise CaptureError("normalizer entry must be a captured executable")
            length = len(tool_root.canonical.encode()) + 1 + len(entry.encode())
            if length > MAX_PATH:
                raise CaptureError("normalizer executable path exceeds its bound")
            budget.record(512 + 6 * length + 16 * (len(dependency_roots) + 2))
            self.executable = tool_root.canonical.rstrip("/") + "/" + entry
            self.tool_root = tool_root
            self.sdk_root = sdk_root
            self.probes = probes
            self.roots = (tool_root, *dependency_roots, sdk_root)
            self._verify()

    def _verify(self):
        for root in self.roots:
            root.verify(False)

    def __call__(self, canonical):
        budget = self.probes.budget
        with budget.scratch(12 * MAX_PATH + 4096):
            path(canonical)
            if canonical not in self.sdk_root.files:
                raise CaptureError("normalizer input must be an already captured SDK file")
            if len(self.sdk_root.canonical.encode()) + 1 + len(canonical.encode()) > MAX_PATH:
                raise CaptureError("normalizer input path exceeds its bound")
            pathname = self.sdk_root.canonical.rstrip("/") + "/" + canonical
            self._verify()
            try:
                result = self.probes.run(
                    (self.executable, "archive", "--merge", pathname, "-o", "-"),
                    {}, timeout=30.0)
            finally:
                self._verify()
            result.require_success()
            if result.stderr:
                raise CaptureError("TAPI normalization emitted diagnostics")
            return result.stdout
