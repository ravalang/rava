"""Share complete loader maps while retaining each command's actual evidence."""
from .bounds import CaptureError
from .inventory import MAX_PATH
from .macho import loader_trace


class Observations:
    def __init__(self, budget):
        budget.record(512)
        self.budget, self.values = budget, {}

    def _work(self, trace):
        for process in trace:
            for image in process.images:
                self.budget.compare(128 + len(image.path.encode()) + len(image.uuid.encode()))
            for path in process.delayed:
                self.budget.compare(64 + len(path.encode()))

    def retain(self, raw):
        before, records = self.budget.retained, self.budget.records
        observed = loader_trace(raw, self.budget)
        charge, rows = self.budget.retained - before, self.budget.records - records
        with self.budget.scratch(16 * MAX_PATH + 1024):
            self._work(observed)
            prior = self.values.get(observed)
            if prior is not None:
                del observed
                self.budget.release(charge)
                self.budget.release_records(rows)
                return prior
            self.budget.record(256)
            self.values[observed] = observed
            return observed

    def compare(self, raw, expected):
        before, records = self.budget.retained, self.budget.records
        observed = loader_trace(raw, self.budget)
        charge, rows = self.budget.retained - before, self.budget.records - records
        with self.budget.scratch(16 * MAX_PATH + 1024):
            self._work(observed)
            equal = observed == expected
        del observed
        self.budget.release(charge)
        self.budget.release_records(rows)
        if not equal:
            raise CaptureError('Mach-O executable image map changed before publication')
