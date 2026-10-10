#!/usr/bin/env python3
"""Retain controlled cases over the actual reviewed P03 macOS two-pack execution.

Authority: P03-E-PENDING-PACK-REVIEW.md. Only pending pack files are copied.
Clean replay reads the original, unchanged review/execution and uses specific
private physical-path overrides. Resealed negative controls are explicitly
adversarial fixtures; they grant no execution or publication authority.
"""
from contextlib import contextmanager
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import stat
import subprocess
import sys

HERE = Path(__file__).resolve()
REPLAY = HERE.with_name("publish.py")
CHUNK = 64 * 1024
MAX_CONTROL = 64 * 1024
MAX_REPORT = 8 * 1024 * 1024
MAX_FILES = 65_536


def require(condition, detail):
    if not condition:
        raise ValueError(detail)


def load_replay():
    raw = REPLAY.read_bytes()
    # The source manifest covers this tracked sibling; the size bound stays.
    require(len(raw) <= CHUNK, "replay script exceeds its bound")
    spec = importlib.util.spec_from_file_location("p03_real_cases_replay", REPLAY)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def limited_bytes(filename, maximum):
    descriptor = os.open(filename, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC)
    try:
        before = os.fstat(descriptor)
        require(stat.S_ISREG(before.st_mode) and before.st_size <= maximum,
                "controlled file exceeds its regular-file bound")
        pieces = bytearray()
        while len(pieces) <= maximum:
            block = os.read(descriptor, min(CHUNK, maximum + 1 - len(pieces)))
            if not block:
                break
            pieces.extend(block)
        after = os.fstat(descriptor)
        identity = lambda info: (info.st_dev, info.st_ino, info.st_mode, info.st_nlink,
                                 info.st_uid, info.st_gid, info.st_size, info.st_mtime_ns, info.st_ctime_ns)
        require(len(pieces) == before.st_size and identity(after) == identity(before),
                "controlled file changed while reading")
        return bytes(pieces)
    finally:
        os.close(descriptor)


def new_bytes(filename, raw):
    descriptor = os.open(filename, os.O_WRONLY | os.O_CREAT | os.O_EXCL
                         | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600)
    try:
        with os.fdopen(descriptor, "wb", closefd=False) as output:
            output.write(raw)
            output.flush()
    finally:
        os.close(descriptor)


def write_json(filename, value, core, budget, maximum=MAX_REPORT):
    encoded = core["catalog_objects"].encode(value, budget, maximum)
    try:
        budget.hash(len(encoded.data))
        new_bytes(filename, encoded.data)
        return {"file": str(filename), "digest": hashlib.sha256(encoded.data).hexdigest(),
                "length": len(encoded.data)}
    finally:
        charge = encoded.charge
        encoded = None
        budget.release(charge)


@contextmanager
def owned_json(filename, core, budget, maximum):
    length = filename.stat(follow_symlinks=False).st_size
    require(0 < length <= maximum, "controlled JSON exceeds its input bound")
    with budget.scratch(4096 + 66 * length + 2 * CHUNK):
        raw = value = None
        try:
            raw = limited_bytes(filename, maximum)
            value = core["canonical"]._json(raw)
            require(type(value) is dict, "controlled JSON requires an object")
            yield raw, value
        finally:
            raw = value = None


def change_json(filename, mutation, core, budget, maximum):
    with owned_json(filename, core, budget, maximum) as (raw, value):
        try:
            before = hashlib.sha256(raw).hexdigest()
            mutation(value)
            replacement = filename.with_name(filename.name + ".replacement")
            receipt = write_json(replacement, value, core, budget, maximum)
            info = filename.stat(follow_symlinks=False)
            require(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid()
                    and info.st_nlink == 1, "mutation requires an owned private copy")
            os.replace(replacement, filename)
            receipt["file"] = str(filename)
            return receipt, {"file": str(filename), "before": before,
                             "after": receipt["digest"], "length": receipt["length"]}
        finally:
            raw = value = None


def flipped(value):
    require(type(value) is str and bool(value), "mutation requires an actual digest")
    return ("0" if value[0] != "0" else "1") + value[1:]


def worker(options, replay_module):
    """Run one existing full replay with explicit, private adversarial controls."""
    core = replay_module.modules(options.workspace)

    class ControlledReplay(replay_module.Replay):
        def read_review(self, filename, host):
            raw, review, view = super().read_review(filename, host)
            expected = {str(Path(row["pending"]["file"]).parent) for row in review["rows"]}
            self.require({row["original"] for row in controls["input_paths"]} == expected,
                         "controlled mappings must name exactly the two reviewed macOS pack roots")
            self.budget.record(4096 + 1024 * len(controls["input_paths"]))
            mappings = {row["original"]: row["local"] for row in view["input_paths"]}
            for row in controls["input_paths"]:
                self.fields(row, ("original", "local"))
                self.absolute(row["original"])
                self.absolute(row["local"])
                self.require(row["original"] != "/", "controlled translation cannot replace a namespace")
                mappings[row["original"]] = row["local"]
            self.require(len(mappings) <= 16, "controlled mappings exceed the existing view bound")
            local_view = {**view, "input_paths": [{"original": key, "local": value}
                                                  for key, value in sorted(mappings.items())]}
            return raw, review, local_view

        def replay_pack(self, selected, review, view, execution, bindings):
            private = selected
            key = selected["pending"]["file"]
            replacement = controls["receipts"].get(key)
            if replacement is not None:
                self.fields(replacement, ("digest", "length"))
                self.identity(replacement["digest"])
                self.require(type(replacement["length"]) is int
                             and 0 < replacement["length"] <= replay_module.MAX_PENDING,
                             "adversarial pending receipt exceeds its bound")
                private = {**private, "pending": {**private["pending"], **replacement}}
            if controls["reviewer_pair"] == [selected["target"], selected["profile"]]:
                private = {**private, "reviewer": ""}
            return super().replay_pack(private, review, view, execution, bindings)

    replay = None
    controls = None
    result = {"schema": "rava.retained-pending-real-case", "version": 1,
              "case": options._case_name, "status": "unexpected", "refusal": None,
              "replay": None, "budget": None, "controls": None}
    try:
        replay = ControlledReplay(core, options._metadata)
        length = Path(options._worker_fixture).stat(follow_symlinks=False).st_size
        require(0 < length <= MAX_CONTROL, "adversarial controls exceed their bound")
        replay.budget.reserve(4096 + 66 * length + 2 * CHUNK)
        raw_controls = limited_bytes(options._worker_fixture, MAX_CONTROL)
        result["controls"] = {"file": options._worker_fixture,
                              "digest": hashlib.sha256(raw_controls).hexdigest(), "length": len(raw_controls)}
        controls = core["canonical"]._json(raw_controls)
        raw_controls = None
        replay.fields(controls, ("schema", "version", "case", "input_paths", "receipts", "reviewer_pair"))
        replay.require(controls["schema"] == "rava.pending-adversarial-controls"
                       and controls["version"] == 1 and controls["case"] == options._case_name,
                       "adversarial control identity differs")
        replay.require(type(controls["input_paths"]) is list and len(controls["input_paths"]) == 2
                       and type(controls["receipts"]) is dict and len(controls["receipts"]) <= 2,
                       "adversarial pack controls differ")
        result["replay"] = replay.run(options.review, options._view, options.workspace,
                                      validate_only=True)
        result["status"] = "validated"
    except (core["bounds"].CaptureError, OSError, ValueError) as error:
        result["status"] = "refused"
        detail = str(error).encode("utf-8")[:4096].decode("utf-8", "ignore")
        result["refusal"] = {"type": type(error).__name__, "detail": detail}
    finally:
        if replay is not None:
            result["budget"] = core["execution_io"].counters(replay.budget)
    raw = None
    try:
        raw = json.dumps(result, sort_keys=True, ensure_ascii=True, separators=(",", ":")).encode() + b"\n"
        require(len(raw) <= MAX_CONTROL, "case result exceeds its retained control bound")
        sys.stdout.buffer.write(raw)
        return 0
    finally:
        raw = raw_controls = result = controls = None
        if replay is not None:
            replay.close()


class Campaign:
    def __init__(self, options, module):
        self.options, self.module = options, module
        self.workspace = Path(options.workspace).resolve(strict=True)
        self.review = Path(options.review).resolve(strict=True)
        self.output = Path(options.output).parent.resolve(strict=True) / Path(options.output).name
        require(not self.output.exists() and not self.output.is_symlink(),
                "real-case output must be a fresh controlled directory")
        self.core = module.modules(self.workspace)
        self.parent = module.Replay(self.core, 256 * module.MAX_JSON)
        self.host = "macos" if sys.platform == "darwin" else "linux"
        self.review_raw, self.document, self.view = self.parent.read_review(str(self.review), self.host)
        self.parent.execution(self.document, self.view)
        self.packs = []
        self.cases = []
        self.report = {"schema": "rava.retained-pending-real-cases", "version": 1,
                       "status": "running", "source_commit": self.document["source_commit"],
                       "host": self.host, "review": {"file": str(self.review),
                           "digest": hashlib.sha256(self.review_raw).hexdigest(), "length": len(self.review_raw)},
                       "scope": "pending-pack-files-only; validate-only; no compiled artifact copies",
                       "replay_script": {"file": str(REPLAY), "digest": hashlib.sha256(REPLAY.read_bytes()).hexdigest()},
                       "runner": {"file": str(HERE), "digest": hashlib.sha256(HERE.read_bytes()).hexdigest()},
                       "original_before": None, "original_after": None, "cases": self.cases}

    def initialize(self):
        for index, selected in enumerate(self.document["rows"]):
            original = selected["pending"]["file"]
            local = self.parent.translated(original, self.view["input_paths"])
            require(Path(local).name == "pending.json", "actual pending receipt requires its fixed index")
            root = self.parent.root(Path(local).parent)
            require(not self.output.is_relative_to(Path(root.canonical))
                    and not Path(root.canonical).is_relative_to(self.output),
                    "controlled output must remain outside original pack roots")
            files = []
            selectors = {}
            with self.parent.document(root, "pending.json", self.module.MAX_PENDING,
                                      selected["pending"]) as (raw, pending):
                try:
                    self.parent.check_names(root, pending)
                    names = ["pending.json", *("objects/" + row["digest"] for row in pending["objects"]),
                             *(row["file"] for row in pending["checks"]),
                             *(row[stream]["file"] for row in pending["probes"] for stream in ("stdout", "stderr"))]
                    require(len(names) <= MAX_FILES and len(set(names)) == len(names),
                            "actual pack file inventory is not unique and bounded")
                    selectors.update(object="objects/" + pending["objects"][0]["digest"],
                                     check=pending["checks"][0]["file"],
                                     probe=pending["probes"][0]["stdout"]["file"],
                                     compiler=pending["base"]["compiler"])
                    for name in sorted(names):
                        self.parent.budget.record(1024 + 6 * len(name.encode()))
                        actual = root.capture_file(name)
                        files.append(dict(actual))
                finally:
                    raw = pending = names = None
            self.parent.budget.record(4096)
            self.packs.append({"ordinal": index, "target": selected["target"], "profile": selected["profile"],
                               "original": original, "root": root, "files": files, "selectors": selectors})
        require(len({str(Path(pack["original"]).parent) for pack in self.packs}) == 2,
                "actual reviewed rows require two separate original macOS pack roots")
        self.output.mkdir(mode=0o700)
        snapshot = {"schema": "rava.pending-original-file-snapshot", "version": 1,
                    "packs": [{"pending": pack["original"], "physical_root": pack["root"].canonical,
                               "files": pack["files"]} for pack in self.packs]}
        self.report["original_before"] = write_json(self.output / "original-before.json", snapshot,
                                                    self.core, self.parent.budget)
        snapshot = None

    def copy_pack(self, pack, destination):
        destination.mkdir(mode=0o700)
        for directory in ("objects", "checks", "probes"):
            (destination / directory).mkdir(mode=0o700)
        root = pack["root"]
        for expected in pack["files"]:
            name = expected["path"]
            root._verify_file(name, True)
            parent = root._parent(name.split("/")[:-1])
            descriptor = None
            try:
                descriptor = os.open(name.split("/")[-1], self.core["inventory"].FILE_FLAGS, dir_fd=parent)
                require(self.core["inventory"].revision(os.fstat(descriptor)) == root._file_bindings[name],
                        "original pack file changed before copying")
                target = destination / name
                output = os.open(target, os.O_WRONLY | os.O_CREAT | os.O_EXCL
                                 | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600)
                try:
                    digest, length = hashlib.sha256(), 0
                    with os.fdopen(output, "wb", closefd=False) as copied:
                        while True:
                            block = os.read(descriptor, CHUNK)
                            if not block:
                                break
                            self.parent.budget.hash(len(block))
                            length += len(block)
                            require(length <= expected["length"], "original pack file grew while copying")
                            digest.update(block)
                            copied.write(block)
                        copied.flush()
                    require(length == expected["length"] and digest.hexdigest() == expected["digest"],
                            "controlled copy differs from the actual original pack receipt")
                finally:
                    os.close(output)
                require(self.core["inventory"].revision(os.fstat(descriptor)) == root._file_bindings[name],
                        "original pack file changed while copying")
            finally:
                if descriptor is not None:
                    os.close(descriptor)
                os.close(parent)
            root._verify_file(name, True)

    def copies(self, name):
        self.parent.budget.record(256 * 1024)
        folder = self.output / name
        folder.mkdir(mode=0o700)
        controlled = folder / "packs"
        controlled.mkdir(mode=0o700)
        mappings, paths = [], []
        for pack in self.packs:
            local = controlled / str(pack["ordinal"])
            self.copy_pack(pack, local)
            mappings.append({"original": str(Path(pack["original"]).parent), "local": str(local)})
            paths.append(local)
        controls = {"schema": "rava.pending-adversarial-controls", "version": 1, "case": name,
                    "input_paths": sorted(mappings, key=lambda row: row["original"]),
                    "receipts": {}, "reviewer_pair": None}
        return folder, paths, controls

    def reseal(self, paths, controls, index, mutation):
        receipt, record = change_json(paths[index] / "pending.json", mutation, self.core,
                                      self.parent.budget, self.module.MAX_PENDING)
        controls["receipts"][self.packs[index]["original"]] = {key: receipt[key] for key in ("digest", "length")}
        return record

    def invoke(self, name, folder, controls_file, expected, *, metadata=None, mutations=()):
        logs = folder / name
        logs.mkdir(mode=0o700)
        maximum = 256 * self.module.MAX_JSON if metadata is None else metadata
        command = [sys.executable, "-B", str(HERE), "--workspace", str(self.workspace),
                   "--review", str(self.review), "--output", str(self.output),
                   "--_worker-fixture", str(controls_file), "--_case-name", folder.name,
                   "--_view", self.host, "--_metadata", str(maximum)]
        controls_raw = limited_bytes(controls_file, MAX_CONTROL)
        controls_receipt = {"file": str(controls_file), "digest": hashlib.sha256(controls_raw).hexdigest(),
                            "length": len(controls_raw)}
        controls_raw = None
        stdout_path, stderr_path = logs / "stdout.json", logs / "stderr.txt"
        self.parent.budget.record(8192)
        record = {"name": name, "controls": controls_receipt, "mode": "adversarial-fixture" if mutations
                  or expected[0] != "validated" else "unmodified-review-and-execution",
                  "command": command, "exit_code": None, "signal": None, "metadata": maximum,
                  "expected": {"status": expected[0], "type": expected[1], "detail_contains": expected[2]},
                  "mutations": list(mutations), "stdout": None, "stderr": None,
                  "outcome": None, "passed": False}
        self.cases.append(record)
        write_json(logs / "invocation.json", record, self.core, self.parent.budget)
        with stdout_path.open("xb") as stdout, stderr_path.open("xb") as stderr:
            completed = subprocess.run(command, stdout=stdout, stderr=stderr, timeout=900,
                                       stdin=subprocess.DEVNULL, close_fds=True)
        stdout = limited_bytes(stdout_path, MAX_CONTROL)
        stderr = limited_bytes(stderr_path, MAX_CONTROL)
        self.parent.budget.record(4096 + 66 * (len(stdout) + len(stderr)))
        record["exit_code"] = completed.returncode if completed.returncode >= 0 else None
        record["signal"] = -completed.returncode if completed.returncode < 0 else None
        record["stdout"] = {"file": str(stdout_path), "digest": hashlib.sha256(stdout).hexdigest(), "length": len(stdout)}
        record["stderr"] = {"file": str(stderr_path), "digest": hashlib.sha256(stderr).hexdigest(), "length": len(stderr)}
        require(completed.returncode == 0 and not stderr, "case worker did not settle through its controlled result")
        outcome = self.core["canonical"]._json(stdout)
        record["outcome"] = outcome
        require(type(outcome) is dict and outcome["case"] == folder.name,
                "case result does not name its exact controlled input")
        require(outcome["controls"] == controls_receipt, "worker consumed different adversarial controls")
        controls_raw = limited_bytes(controls_file, MAX_CONTROL)
        require(hashlib.sha256(controls_raw).hexdigest() == controls_receipt["digest"],
                "adversarial controls changed while the worker ran")
        controls_raw = None
        if expected[0] == "validated":
            require(outcome["status"] == "validated" and outcome["replay"]["status"] == "validated"
                    and tuple((row["target"], row["profile"]) for row in outcome["replay"]["rows"]) == self.module.ROWS,
                    "clean controlled replay did not establish both original macOS rows")
        else:
            require(outcome["status"] == "refused" and outcome["refusal"]["type"] == expected[1]
                    and any(detail in outcome["refusal"]["detail"] for detail in
                            (expected[2] if isinstance(expected[2], list) else [expected[2]])),
                    "negative case did not reach its intended refusal")
        record["original_after"] = self.original_check()
        record["passed"] = True
        write_json(logs / "outcome.json", record, self.core, self.parent.budget)
        return outcome

    def original_check(self):
        self.parent.verify()
        for pack in self.packs:
            root = pack["root"]
            with self.parent.budget.scratch(4096 + 512 * len(pack["files"])):
                self.parent.entries(root, "", {"objects", "checks", "probes", "pending.json"}, directories=True)
                for directory in ("objects", "checks", "probes"):
                    self.parent.entries(root, directory, {row["path"].split("/")[-1] for row in pack["files"]
                                                         if row["path"].startswith(directory + "/")})
            for expected in pack["files"]:
                require(root.capture_file(expected["path"]) == expected, "original pack bytes changed during adversarial cases")
                root._verify_file(expected["path"], True)
        return {"unchanged": True, "snapshot_digest": self.report["original_before"]["digest"],
                "files": sum(len(pack["files"]) for pack in self.packs)}

    def run(self):
        self.initialize()
        folder, paths, controls = self.copies("clean")
        controls_file = folder / "controls.json"
        write_json(controls_file, controls, self.core, self.parent.budget, MAX_CONTROL)
        measured = self.invoke("full-two-macos-pack-replay", folder, controls_file, ("validated", None, None))
        peak = measured["budget"]["peak"]
        require(type(peak) is int and peak > 2 * CHUNK, "actual replay must measure a nonzero bounded peak")
        exact = self.invoke("exact-metadata", folder, controls_file, ("validated", None, None), metadata=peak)
        require(exact["replay"]["catalog"] == measured["replay"]["catalog"], "exact replay changed the complete catalog")
        self.invoke("one-byte-short-metadata", folder, controls_file,
                    ("refused", "CaptureError", "metadata limit"), metadata=peak - 1)
        for name, selector in (("changed-pending", "pending"), ("changed-object", "object"),
                               ("changed-check", "check"), ("changed-probe", "probe")):
            folder, paths, controls = self.copies(name)
            path = paths[0] / ("pending.json" if selector == "pending" else self.packs[0]["selectors"][selector])
            before = next(row["digest"] for row in self.packs[0]["files"]
                          if row["path"] == path.relative_to(paths[0]).as_posix())
            with path.open("ab") as output:
                output.write(b"controlled-change")
            mutation = {"file": str(path), "before": before, "operation": "append controlled bytes; retain original receipt"}
            controls_file = folder / "controls.json"
            write_json(controls_file, controls, self.core, self.parent.budget, MAX_CONTROL)
            detail = "retained probe bytes differ" if selector == "probe" else "reviewed input receipt differs"
            self.invoke(name, folder, controls_file, ("refused", "CaptureError", detail), mutations=[mutation])
        for name, field in (("wrong-row", "row"), ("wrong-source", "source"), ("wrong-helper", "helper_sha256")):
            folder, paths, controls = self.copies(name)

            def mutate(pending):
                if field == "row":
                    pending["row"]["profile"] = "release" if pending["row"]["profile"] == "development" else "development"
                else:
                    pending["provenance"][field] = flipped(pending["provenance"][field])

            mutation = self.reseal(paths, controls, 0, mutate)
            controls_file = folder / "controls.json"
            write_json(controls_file, controls, self.core, self.parent.budget, MAX_CONTROL)
            detail = "pending row selection differs" if field == "row" else "pending build provenance differs"
            self.invoke(name, folder, controls_file, ("refused", "CaptureError", detail), mutations=[mutation])
        folder, paths, controls = self.copies("empty-reviewer")
        controls["reviewer_pair"] = [self.packs[0]["target"], self.packs[0]["profile"]]
        controls_file = folder / "controls.json"
        write_json(controls_file, controls, self.core, self.parent.budget, MAX_CONTROL)
        self.invoke("empty-reviewer", folder, controls_file,
                    ("refused", "CaptureError", "maintainer and reviewer identities"),
                    mutations=[{"operation": "empty the reviewer in one adversarial selected row"}])
        folder, paths, controls = self.copies("missing-object")
        path = paths[0] / self.packs[0]["selectors"]["object"]
        path.unlink()
        controls_file = folder / "controls.json"
        write_json(controls_file, controls, self.core, self.parent.budget, MAX_CONTROL)
        self.invoke("missing-object", folder, controls_file, ("refused", "FileNotFoundError", "No such file"),
                    mutations=[{"file": str(path), "operation": "remove only the controlled object"}])
        folder, paths, controls = self.copies("extra-object")
        source = paths[0] / self.packs[0]["selectors"]["object"]
        name = next(f"{ordinal:064x}" for ordinal in range(MAX_FILES + 1)
                    if not (paths[0] / "objects" / f"{ordinal:064x}").exists())
        extra = paths[0] / "objects" / name
        descriptor = os.open(source, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC)
        try:
            before = os.fstat(descriptor)
            require(stat.S_ISREG(before.st_mode), "extra-object source must be a controlled regular copy")
            length = 0
            with extra.open("xb") as output:
                while True:
                    block = os.read(descriptor, CHUNK)
                    if not block:
                        break
                    length += len(block)
                    require(length <= before.st_size, "controlled object grew while copying")
                    output.write(block)
            require(length == before.st_size, "controlled object changed while copying")
        finally:
            os.close(descriptor)
        controls_file = folder / "controls.json"
        write_json(controls_file, controls, self.core, self.parent.budget, MAX_CONTROL)
        self.invoke("extra-object", folder, controls_file, ("refused", "CaptureError", "pending directory"),
                    mutations=[{"file": str(extra), "operation": "add unlisted canonical object copy"}])
        folder, paths, controls = self.copies("conflicting-duplicate")
        shared = self.packs[0]["selectors"]["compiler"]
        require(shared == self.packs[1]["selectors"]["compiler"], "actual paired profiles lack their shared compiler preimage")

        def conflict(pending):
            row = next(row for row in pending["objects"] if row["digest"] == shared)
            require(row["kind"] == "semantic-sources" and row["references"] == [],
                    "actual compiler preimage differs from the existing exact semantic role")
            row["kind"] = "private-bridge"

        mutation = self.reseal(paths, controls, 1, conflict)
        controls_file = folder / "controls.json"
        write_json(controls_file, controls, self.core, self.parent.budget, MAX_CONTROL)
        self.invoke("conflicting-duplicate", folder, controls_file,
                    # Objects replay in digest order, so the changed role meets either the
                    # cross-pack conflict or a typed reference first; both refuse the pack.
                    ("refused", "CaptureError", ["conflicting roles or references",
                                                 "pending typed reference has no exact object"]),
                    mutations=[mutation])
        self.report["original_after"] = self.original_check()
        require(len(self.cases) == 14 and all(case["passed"] for case in self.cases), "real-case campaign is incomplete")
        self.report["status"] = "passed"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--workspace", required=True)
    parser.add_argument("--review", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument("--_worker-fixture", help=argparse.SUPPRESS)
    parser.add_argument("--_case-name", help=argparse.SUPPRESS)
    parser.add_argument("--_view", choices=("macos", "linux"), help=argparse.SUPPRESS)
    parser.add_argument("--_metadata", type=int, default=256 * 1024 * 1024, help=argparse.SUPPRESS)
    options = parser.parse_args(argv)
    module = load_replay()
    if options._worker_fixture:
        return worker(options, module)
    campaign = Campaign(options, module)
    try:
        try:
            campaign.run()
        except BaseException as error:
            campaign.report["status"] = "failed"
            campaign.report["failure"] = campaign.core["execution_io"].failure(error)
            raise
        finally:
            if campaign.output.exists():
                try:
                    if campaign.report["original_before"] is not None:
                        campaign.report["original_after"] = campaign.original_check()
                except BaseException as error:
                    campaign.report["status"] = "failed"
                    campaign.report["original_after"] = {"unchanged": False,
                        "failure": campaign.core["execution_io"].failure(error)}
                    raise
                finally:
                    campaign.report["budget"] = campaign.core["execution_io"].counters(campaign.parent.budget)
                    write_json(campaign.output / "result.json", campaign.report,
                               campaign.core, campaign.parent.budget)
        print(json.dumps({"status": campaign.report["status"], "cases": len(campaign.cases),
                          "result": str(campaign.output / "result.json")}, sort_keys=True))
        return 0
    finally:
        campaign.review_raw = campaign.document = campaign.view = None
        campaign.report = campaign.packs = campaign.cases = None
        campaign.parent.close()


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, KeyError, TypeError, StopIteration, subprocess.TimeoutExpired) as error:
        print("real pending cases failed: " + str(error)[:4096], file=sys.stderr)
        raise SystemExit(1)
