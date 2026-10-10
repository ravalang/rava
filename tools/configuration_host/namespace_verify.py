"""Verify all retained queries with one pinned scan of each directory."""
from bisect import bisect_left
import os

from .bounds import CaptureError
from .inventory import MAX_PATH, path, revision


def verify_searches(root):
    budget = root.budget
    count = len(root.searches)
    if not count:
        return
    # Group lists, borrowed-name indexes, match counters, sorted iteration and
    # one encoded directory entry/candidate coexist throughout this pass.
    amount = 2048 + 1024 * count + 16 * MAX_PATH
    with budget.scratch(amount):
        groups = {}
        for (directory, tag, value), expected in root.searches.items():
            budget.compare(64 + len(directory.encode()) + len(value.encode()))
            groups.setdefault(directory, []).append((tag, value, expected))
        for directory, queries in groups.items():
            _directory(root, directory, queries)
        del directory, queries, groups


def _directory(root, directory, queries):
    budget = root.budget
    if directory in root._absent_directories:
        try:
            root._observe_absence(directory)
        except OSError as error:
            raise CaptureError("absent native directory became a different path kind") from error
        if any(row["candidates"] for _, _, row in queries):
            raise CaptureError("native search candidate namespace changed")
        return
    expected_identity = root._directory_bindings.get(directory)
    if expected_identity is None:
        raise CaptureError("native search directory has no retained observation")
    try:
        descriptor = root._parent(directory.split("/") if directory else [])
    except OSError as error:
        raise CaptureError("native search directory changed its path kind") from error
    try:
        before = os.fstat(descriptor)
        if (before.st_dev, before.st_ino) != expected_identity:
            raise CaptureError("native search directory changed")
        indexes = {"file": {}, "library": {}, "framework": {}}
        counts = [0] * len(queries)
        for index, (tag, value, row) in enumerate(queries):
            indexes[tag][value] = (index, row)

        def found(entry, match):
            if match is None:
                return
            index, row = match
            selected = path(directory + "/" + entry if directory else entry)
            candidates = row["candidates"]
            # Each binary-search comparison is bounded by the candidate's path
            # length. Charge its worst-case count before performing the lookup.
            budget.compare((len(selected.encode()) + 1) * (len(candidates).bit_length() + 1))
            at = bisect_left(candidates, selected)
            if at == len(candidates) or candidates[at] != selected:
                raise CaptureError("native search candidate namespace changed")
            counts[index] += 1
            if counts[index] > len(candidates):
                raise CaptureError("native search candidate namespace changed")

        with os.scandir(descriptor) as entries:
            for entry in entries:
                name = entry.name
                length = len(os.fsencode(name))
                budget.compare(1 + length)
                if indexes["file"]:
                    budget.compare(length)
                    found(name, indexes["file"].get(name))
                if indexes["framework"]:
                    budget.compare(min(10, length))
                    if name.endswith(".framework"):
                        budget.compare(length - 10)
                        found(name, indexes["framework"].get(name[:-10]))
                if indexes["library"]:
                    budget.compare(min(3, length))
                if indexes["library"] and name.startswith("lib"):
                    budget.compare(length - 3)
                    at = name.find(".", 3)
                    while at >= 0 and at + 1 < len(name):
                        budget.compare(len(os.fsencode(name[3:at])))
                        found(name, indexes["library"].get(name[3:at]))
                        at = name.find(".", at + 1)
        if revision(os.fstat(descriptor)) != revision(before):
            raise CaptureError("native search directory changed during enumeration")
        reopened = root._parent(directory.split("/") if directory else [])
        try:
            current = os.fstat(reopened)
            if (current.st_dev, current.st_ino) != expected_identity:
                raise CaptureError("native search directory pathname changed")
        finally:
            os.close(reopened)
        for count, (_, _, row) in zip(counts, queries):
            if count != len(row["candidates"]):
                raise CaptureError("native search candidate namespace changed")
    finally:
        os.close(descriptor)
