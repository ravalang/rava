#!/usr/bin/env python3
"""Coordinator-only macOS replay of explicitly reviewed immutable pending host packs.

Authority and bounds: P03-E-PENDING-PACK-REVIEW.md. The caller supplies actual
review identities and exact execution/pack receipts. Shared Rust readback and
platform activation remain subsequent coordinator operations.
"""
from contextlib import ExitStack, contextmanager
import argparse
import hashlib
import importlib
import os
from pathlib import Path
import re
import stat
import sys

MACOS = "aarch64-apple-darwin"
LINUX = "aarch64-unknown-linux-gnu"
ROWS = tuple((target, profile) for target in (MACOS,)
             for profile in ("development", "release"))
MAX_JSON = 1024 * 1024
MAX_PENDING = 16 * MAX_JSON
CHUNK = 64 * 1024


def modules(workspace):
    """Import only the existing host implementation in the selected workspace."""
    workspace = Path(workspace).resolve(strict=True)
    sys.path.insert(0, str(workspace / "tools"))
    names = ("bounds", "catalog_assembly", "catalog_objects", "catalog_publication",
             "inventory", "execution", "execution_io", "execution_plan")
    result = {name: importlib.import_module("configuration_host." + name) for name in names}
    result["canonical"] = importlib.import_module("configuration_catalog")
    expected = workspace / "tools"
    for value in result.values():
        if not Path(value.__file__).resolve().is_relative_to(expected):
            raise ValueError("qualification modules differ from the selected workspace")
    return result


class Replay:
    def __init__(self, core, maximum):
        self.core = core
        self.Error = core["bounds"].CaptureError
        if not 0 < maximum <= 256 * MAX_JSON:
            raise self.Error("replay metadata allowance exceeds the approved limit")
        self.budget = core["bounds"].Budget(core["bounds"].Limits(
            metadata=maximum, records=262_144, hash_work=64 * 1024 * 1024 * 1024,
            namespace_work=256 * 1024 * 1024))
        self.budget.reserve(64 * 1024)
        self.stack = ExitStack()
        self.roots = {}
        self.directories = {}
        self.pack_names = []
        self.assembly = core["catalog_assembly"].Assembly(self.budget)

    def close(self):
        self.stack.close()

    def require(self, condition, detail):
        if not condition:
            raise self.Error(detail)

    def fields(self, value, names):
        self.core["catalog_assembly"].fields(value, names)

    def text(self, value):
        return self.core["execution_io"].text(value)

    def absolute(self, value):
        return self.core["catalog_publication"].absolute(self.text(value))

    def identity(self, value):
        return self.core["catalog_objects"].digest(value)

    def root(self, selected):
        selected = self.absolute(os.fspath(selected))
        if selected not in self.roots:
            self.budget.record(1024)
            value = self.core["inventory"].Root(selected, self.budget)
            self.stack.callback(value.close)
            self.roots[selected] = value
        return self.roots[selected]

    def receipt(self, value):
        self.fields(value, ("file", "digest", "length"))
        self.absolute(value["file"])
        self.identity(value["digest"])
        self.require(type(value["length"]) is int and 0 < value["length"] <= MAX_PENDING,
                     "reviewed file length exceeds its bound")

    def file(self, filename):
        selected = Path(self.absolute(filename))
        self.core["inventory"].path(selected.name)
        return self.root(selected.parent), selected.name

    @contextmanager
    def document(self, root, name, maximum, expected=None, *, canonical=True):
        """Decoded ownership and original bytes settle before their arena."""
        actual = root.capture_file(name)
        self.require(actual["path"] == name and not root.aliases,
                     "review input files require literal no-follow paths")
        length = actual["length"]
        self.require(0 < length <= maximum, "review input exceeds its JSON byte bound")
        if expected is not None:
            self.require(actual["digest"] == expected["digest"]
                         and length == expected["length"], "reviewed input receipt differs")
        with self.budget.scratch(4096 + 66 * length + 2 * CHUNK):
            parent = root._parent(name.split("/")[:-1])
            descriptor = None
            raw = value = buffer = encoded = None
            try:
                descriptor = os.open(name.split("/")[-1], self.core["inventory"].FILE_FLAGS,
                                     dir_fd=parent)
                self.require(self.core["inventory"].revision(os.fstat(descriptor))
                             == root._file_bindings[name], "review input changed before parsing")
                buffer = bytearray(length)
                offset = 0
                while offset < length:
                    block = os.read(descriptor, min(CHUNK, length - offset))
                    self.require(bool(block), "review input was truncated")
                    buffer[offset:offset + len(block)] = block
                    offset += len(block)
                    del block
                raw = bytes(buffer)
                del buffer
                buffer = None
                value = self.core["canonical"]._json(raw)
                self.require(type(value) is dict, "review JSON needs one object")
                if canonical:
                    encoded = self.core["catalog_objects"].encode(value, self.budget, maximum)
                    try:
                        self.budget.compare(len(raw) + len(encoded.data))
                        self.require(encoded.data == raw, "review JSON bytes are not canonical")
                    finally:
                        charge = encoded.charge
                        encoded = None
                        self.budget.release(charge)
                self.require(self.core["inventory"].revision(os.fstat(descriptor))
                             == root._file_bindings[name], "review input changed while parsing")
                root._verify_file(name, False)
                yield raw, value
                root._verify_file(name, False)
                root.verify_root()
            finally:
                raw = value = buffer = encoded = None
                if descriptor is not None:
                    os.close(descriptor)
                os.close(parent)

    def hold_document(self, filename, maximum, expected=None, *, canonical=True):
        root, name = self.file(filename)
        return self.stack.enter_context(self.document(root, name, maximum, expected,
                                                     canonical=canonical))

    def same(self, left, right):
        with self.budget.scratch(8192):
            a = self.core["catalog_objects"].encode(left, self.budget, MAX_PENDING)
            b = None
            try:
                b = self.core["catalog_objects"].encode(right, self.budget, MAX_PENDING)
                self.budget.compare(len(a.data) + len(b.data))
                return a.data == b.data
            finally:
                charge = a.charge + (0 if b is None else b.charge)
                a = b = None
                self.budget.release(charge)

    def entries(self, root, directory, expected, *, directories=False):
        """Check exact membership and the identity of every pinned child directory."""
        with self.budget.scratch(4096 + 256 * (len(expected) + 1)):
            descriptor = root._parent(directory.split("/") if directory else [])
            observed = set()
            try:
                info = os.fstat(descriptor)
                key = (root.canonical, directory)
                identity = (info.st_dev, info.st_ino)
                previous = self.directories.get(key)
                if previous is None:
                    self.budget.record(512 + 6 * len(directory.encode()))
                    self.directories[key] = identity
                else:
                    self.require(previous == identity, "pending child directory changed")
                with os.scandir(descriptor) as iterator:
                    for entry in iterator:
                        self.require(len(observed) < len(expected), "pending directory has extra members")
                        self.core["inventory"].path(entry.name)
                        self.require(entry.name in expected, "pending directory membership differs")
                        wanted = entry.name != "pending.json" if directories else False
                        self.require(entry.is_dir(follow_symlinks=False) if wanted
                                     else entry.is_file(follow_symlinks=False),
                                     "pending member has a different physical kind")
                        observed.add(entry.name)
                self.require(observed == expected, "pending directory is incomplete")
            finally:
                os.close(descriptor)

    def check_names(self, root, index):
        # Expected-name sets and split leaf strings coexist with the observed
        # directory set. Admit them before any derived membership allocation.
        maximum = max(4, len(index["objects"]), len(index["checks"]), 2 * len(index["probes"]))
        with self.budget.scratch(4096 + 512 * maximum):
            self.entries(root, "", {"objects", "checks", "probes", "pending.json"}, directories=True)
            self.entries(root, "objects", {row["digest"] for row in index["objects"]})
            self.entries(root, "checks", {row["file"].split("/")[-1] for row in index["checks"]})
            self.entries(root, "probes", {row[stream]["file"].split("/")[-1]
                                         for row in index["probes"] for stream in ("stdout", "stderr")})

    def translated(self, value, mappings):
        self.absolute(value)
        matches = [row for row in mappings if value == row["original"]
                   or value.startswith(row["original"].rstrip("/") + "/")]
        if not matches:
            return value
        row = max(matches, key=lambda item: len(item["original"]))
        suffix = value[len(row["original"]):]
        return self.absolute(row["local"].rstrip("/") + suffix)

    def read_review(self, filename, host):
        raw, value = self.hold_document(filename, 64 * 1024)
        self.fields(value, ("schema", "version", "workspace", "source_commit", "coordinator", "execution", "rows", "views"))
        self.require(value["schema"] == "rava.macos-retained-host-qualification-review"
                     and type(value["version"]) is int and value["version"] == 1,
                     "retained review schema differs")
        self.absolute(value["workspace"])
        self.require(host == "macos" and bool(self.text(value["coordinator"]).strip()),
                     "macOS review requires the named coordinator and Mac physical view")
        self.require(type(value["source_commit"]) is str
                     and re.fullmatch(r"[0-9a-f]{40}", value["source_commit"]),
                     "review requires the exact source commit")
        self.receipt(value["execution"])
        self.require(type(value["rows"]) is list and len(value["rows"]) == 2,
                     "review requires exactly two macOS rows")
        for selected, expected in zip(value["rows"], ROWS):
            self.fields(selected, ("target", "profile", "pending", "maintainer", "reviewer"))
            self.require((selected["target"], selected["profile"]) == expected,
                         "review rows must name the two exact sorted macOS target/profile pairs")
            self.receipt(selected["pending"])
            for name in ("maintainer", "reviewer"):
                self.require(bool(self.text(selected[name]).strip()), "review identity must be nonempty")
            self.require(selected["maintainer"] == value["coordinator"],
                         "every row requires the named coordinator approval")
        self.require(type(value["views"]) is list and len(value["views"]) == 1,
                     "review needs exactly the macOS physical view")
        for item, target in zip(value["views"], (MACOS,)):
            self.fields(item, ("host", "target", "profile", "destination", "input_store",
                               "input_paths", "artifact_roots"))
            self.require(item["host"] == ("macos" if target == MACOS else "linux")
                         and item["target"] == target and item["profile"] in ("development", "release"),
                         "physical view differs from its actual selected platform")
            self.absolute(item["destination"])
            self.absolute(item["input_store"])
            for key, fields in (("input_paths", ("original", "local")),
                                ("artifact_roots", ("inventory", "root"))):
                self.require(type(item[key]) is list and len(item[key]) <= 16,
                             "physical view mappings exceed their bound")
                previous = None
                for row in item[key]:
                    self.fields(row, fields)
                    first, second = (row[name] for name in fields)
                    self.absolute(second)
                    if key == "input_paths":
                        self.absolute(first)
                        self.require(first != "/", "input path translations need a specific retained root")
                    else:
                        self.identity(first)
                    self.require(previous is None or previous < first,
                                 "physical view mappings must be sorted and unique")
                    previous = first
        selected = value["views"][0]
        return raw, value, selected

    def execution(self, review, view):
        selected = review["execution"]
        filename = self.translated(selected["file"], view["input_paths"])
        raw, value = self.hold_document(filename, MAX_JSON, selected, canonical=False)
        self.fields(value, ("schema", "version", "scope", "source_commit", "status",
                            "plan", "source_manifest", "platforms", "profiles"))
        self.require(value["schema"] == "rava.macos-host-qualification-execution-result"
                     and type(value["version"]) is int and value["version"] == 1
                     and value["scope"] == "macos-only" and value["status"] == "pending-review"
                     and value["source_commit"] == review["source_commit"],
                     "execution does not establish the complete reviewed macOS source")
        self.receipt(value["plan"])
        self.receipt(value["source_manifest"])
        self.require(type(value["platforms"]) is list and len(value["platforms"]) == 1,
                     "macOS execution requires exactly one successful platform")
        platform = self.core["execution"].verify_result(
            value["platforms"][0], MACOS, review["source_commit"],
            Path(filename).parent / "macos", self.budget)
        self.require(type(value["profiles"]) is list and len(value["profiles"]) == 2,
                     "execution requires both macOS pending pack receipts")
        for actual, expected in zip(value["profiles"], review["rows"]):
            self.fields(actual, ("target", "profile", "pending", "digest", "length", "status"))
            self.require(actual["status"] == "pending-review"
                         and actual["target"] == expected["target"] and actual["profile"] == expected["profile"]
                         and actual["pending"] == expected["pending"]["file"]
                         and actual["digest"] == expected["pending"]["digest"]
                         and actual["length"] == expected["pending"]["length"],
                         "review and execution pack receipts differ")
        self.require(self.same(value["profiles"], platform["profiles"]),
                     "execution profile membership differs from its macOS platform result")
        source_file = str(Path(filename).parent / "source.json")
        source_root, source_name = self.file(source_file)
        with self.document(source_root, source_name, MAX_JSON, canonical=False) as (source_raw, source):
            self.budget.hash(len(source_raw))
            self.require(hashlib.sha256(source_raw).hexdigest() == value["source_manifest"]["digest"]
                         and len(source_raw) == value["source_manifest"]["length"],
                         "retained source manifest differs from execution")
            self.core["execution_plan"].manifest(source)
            self.require(source["commit"] == review["source_commit"], "retained source commit differs")
            with self.budget.scratch(2 * MAX_JSON):
                self.core["execution_plan"].check_source(Path(review["workspace"]), source)
            source_raw = source = None
        plan_file = str(Path(filename).parent / "plan.json")
        plan_raw, plan = self.hold_document(plan_file, 64 * 1024, canonical=False)
        self.budget.hash(len(plan_raw))
        self.require(hashlib.sha256(plan_raw).hexdigest() == value["plan"]["digest"]
                     and len(plan_raw) == value["plan"]["length"], "retained plan differs from execution")
        self.core["execution_plan"].validate(plan)
        self.require(plan["workspace"] == review["workspace"]
                     and plan["source_manifest"] == value["source_manifest"]["file"],
                     "original plan workspace or source path differs")
        for control in (value["plan"], value["source_manifest"]):
            selected_root, selected_name = self.file(control["file"])
            observed = selected_root.capture_file(selected_name)
            self.require(observed["digest"] == control["digest"] and observed["length"] == control["length"],
                         "original execution control changed")
        for filename, expected in (
            (Path(filename).parent / "macos/helper/catalog_qualification", platform["helper"]),
            (Path(filename).parent / "macos/release" / platform["release"]["path"], platform["release"]),
        ):
            artifact_root, artifact_name = self.file(str(filename))
            observed = artifact_root.capture_file(artifact_name)
            self.require(observed["digest"] == expected["sha256"] and observed["length"] == expected["bytes"],
                         "retained macOS helper or release artifact changed")
        return value

    def reference_edges(self, kind, value, index):
        if kind in ("semantic-sources", "private-bridge", "tool-data"):
            return ()
        if kind == "standard-catalog":
            return (("private-bridge", value["bridge_digest"]),)
        if kind == "artifact":
            return self.core["catalog_assembly"]._base_references(value)
        if kind == "native-tool":
            return tuple(("tool-data", row["inventory"]) for row in value["data"])
        if kind == "target-image":
            return tuple(("tool-data", identity) for identity in
                         sorted({value["sysroot"], *(row["inventory"] for row in value["prerequisites"])}))
        self.require(kind == "profile-settings", "pending object kind cannot grant qualification")
        found = set()
        def visit(item, depth=0):
            self.require(depth <= 64, "profile reference depth exceeds the existing bound")
            if type(item) is dict:
                for key, child in item.items():
                    if key == "inventory":
                        self.identity(child)
                        self.require(child in index and index[child]["kind"] in ("native-tool", "tool-data"),
                                     "profile references an unrelated inventory")
                        found.add(child)
                    else:
                        visit(child, depth + 1)
            elif type(item) is list:
                for child in item:
                    visit(child, depth + 1)
        visit(value)
        return tuple((index[identity]["kind"], identity) for identity in sorted(found))

    def load_objects(self, root, pending):
        rows = pending["objects"]
        self.require(type(rows) is list and 0 < len(rows) <= 4096, "pending object count differs")
        self.core["catalog_assembly"].ordered(rows, lambda row: row["digest"])
        self.budget.record(1024 + 384 * len(rows))
        index = {}
        edges = 0
        for row in rows:
            self.fields(row, ("digest", "kind", "length", "references"))
            self.identity(row["digest"])
            self.require(row["kind"] in self.core["catalog_objects"].KINDS
                         and row["kind"] not in ("qualification", "evidence")
                         and type(row["length"]) is int and 0 < row["length"] <= 64 * MAX_JSON,
                         "pending object framing or authority differs")
            self.require(type(row["references"]) is list and len(row["references"]) <= 4096,
                         "pending reference count exceeds its bound")
            edges += len(row["references"])
            self.require(edges <= 65_536, "pending typed edge count exceeds its bound")
            for edge in row["references"]:
                self.fields(edge, ("kind", "digest"))
                self.identity(edge["digest"])
            index[row["digest"]] = row
        for row in rows:
            with self.document(root, "objects/" + row["digest"], 64 * MAX_JSON, row) as (raw, value):
                actual = references = None
                try:
                    references = tuple((edge["kind"], edge["digest"]) for edge in row["references"])
                    actual = self.reference_edges(row["kind"], value, index)
                    self.require(references == actual, "pending typed references differ from object contents")
                    for kind, identity in references:
                        self.require(identity in index and index[identity]["kind"] == kind,
                                     "pending typed reference has no exact object")
                    previous = self.assembly.objects.values.get(row["digest"])
                    if previous is not None:
                        self.budget.compare(len(raw) + len(previous.data))
                    identity = self.assembly.objects.add(row["kind"], value, references)
                    self.require(identity == row["digest"] and self.assembly.objects.values[identity].data == raw,
                                 "pending object differs from its immutable canonical preimage")
                finally:
                    raw = value = actual = references = None
        base = pending["base"]
        target = pending["target"]
        if target in self.assembly.bases:
            self.require(self.same(base, self.assembly.bases[target]), "repeated target base differs")
        else:
            with ExitStack() as scoped:
                records = {}
                for row in base["objects"]:
                    source = index.get(row["digest"])
                    self.require(source is not None and source["kind"] == row["kind"]
                                 and source["length"] == row["length"], "base and pending object membership differ")
                    raw, value = scoped.enter_context(self.document(root, "objects/" + row["digest"], MAX_JSON, source))
                    records[row["digest"]] = (row["kind"], raw, value)
                self.assembly.base(base, records)
                records = raw = value = None
        return index

    def observation(self, value, *, pending=False):
        self.fields(value, ("arguments", "environment", "cwd", "exit_code", "failure", "elapsed_ms", "stdout", "stderr"))
        self.require(type(value["arguments"]) is list and 1 <= len(value["arguments"]) <= 4096,
                     "retained probe arguments exceed their bound")
        for argument in value["arguments"]:
            self.text(argument)
        self.absolute(value["arguments"][0])
        environment = value["environment"]
        self.require(type(environment) is dict and len(environment) <= 64,
                     "retained probe environment exceeds its bound")
        for name, content in environment.items():
            self.require(bool(self.text(name)) and "=" not in name, "retained probe environment key differs")
            self.text(content)
        self.absolute(value["cwd"])
        self.require(type(value["exit_code"]) is int and value["exit_code"] == 0
                     and value["failure"] is None and type(value["elapsed_ms"]) is int
                     and 0 <= value["elapsed_ms"] < 1 << 64, "retained probe did not settle successfully")
        streams = {}
        for name in ("stdout", "stderr"):
            selected = value[name]
            self.fields(selected, ("file", "digest", "length") if pending else ("bytes", "sha256"))
            length, identity = ((selected["length"], selected["digest"]) if pending
                                else (selected["bytes"], selected["sha256"]))
            self.identity(identity)
            self.require(type(length) is int and 0 <= length <= MAX_JSON, "retained probe output exceeds its bound")
            streams[name] = {"bytes": length, "sha256": identity}
        selected = {key: value[key] for key in ("arguments", "environment", "cwd", "exit_code", "failure", "elapsed_ms")}
        selected.update(streams)
        encoded = self.core["catalog_objects"].encode(selected, self.budget, MAX_JSON)
        try:
            self.budget.hash(len(encoded.data))
            return hashlib.sha256(encoded.data).hexdigest()
        finally:
            charge = encoded.charge
            selected = streams = encoded = None
            self.budget.release(charge)

    def load_checks(self, root, pending, row, review, execution):
        probes = pending["probes"]
        self.require(type(probes) is list and 0 < len(probes) <= 4096, "pending probes are missing or exceed their bound")
        self.budget.record(1024 + 256 * len(probes))
        observations = set()
        stream_total = 0
        for at, value in enumerate(probes):
            observations.add(self.observation(value, pending=True))
            for name in ("stdout", "stderr"):
                selected = value[name]
                self.require(selected["file"] == f"probes/{at:05}.{name}", "retained probe stream path differs")
                observed = root.capture_file(selected["file"])
                stream_total += observed["length"]
                self.require(observed["path"] == selected["file"] and not root.aliases
                             and observed["length"] == selected["length"] and observed["digest"] == selected["digest"],
                             "retained probe bytes differ")
        self.require(stream_total <= self.budget.limits.evidence, "pending raw probe evidence exceeds its bound")
        checks = pending["checks"]
        self.require(type(checks) is list and len(checks) == 7, "pending pack needs seven checks")
        self.core["catalog_assembly"].ordered(checks, lambda value: value["key"])
        self.require({value["key"] for value in checks} == self.core["catalog_assembly"].CHECKS,
                     "pending check keys differ")
        outcomes = {}
        check_bytes = 0
        with ExitStack() as held:
            for selected in checks:
                self.fields(selected, ("key", "file", "digest", "length"))
                self.identity(selected["digest"])
                self.require(selected["file"] == "checks/" + selected["key"] + ".json", "pending check path differs")
                raw, value = held.enter_context(self.document(root, selected["file"], MAX_PENDING, selected))
                check_bytes += len(raw)
                self.require(check_bytes <= self.budget.limits.evidence, "pending check evidence exceeds its bound")
                self.fields(value, ("schema", "version", "target", "profile", "key", "status",
                                    "toolchain_digest", "compiler_artifact", "details"))
                self.require(value["schema"] == "rava.host-qualification-check"
                             and type(value["version"]) is int and value["version"] == 1
                             and value["target"] == row.target and value["profile"] == row.profile
                             and value["key"] == selected["key"] and value["status"] == "passed"
                             and value["toolchain_digest"] == row.toolchain_digest
                             and value["compiler_artifact"] == row.compiler_artifact,
                             "pending check differs from the reviewed Toolchain")
                self.match_observations(value["details"], observations)
                outcomes[selected["key"]] = value
            provenance = pending["provenance"]
            self.fields(provenance, ("source", "build_command", "helper_sha256"))
            self.require(provenance["source"] == review["source_commit"]
                         and provenance["helper_sha256"] == next(item for item in execution["platforms"]
                                                                  if item["target"] == row.target)["helper"]["sha256"],
                         "pending build provenance differs from actual execution")
            self.require(type(provenance["build_command"]) is list and 1 <= len(provenance["build_command"]) <= 4096,
                         "pending build provenance lacks its exact command")
            for argument in provenance["build_command"]:
                self.text(argument)
            self.require(self.same(outcomes["compiler-identity"]["details"]["provenance"], provenance),
                         "compiler check build provenance differs")
            self.assembly.qualify(row, outcomes, review["maintainer"], review["reviewer"])
            outcomes = raw = value = None

    def match_observations(self, value, observations, depth=0):
        self.require(depth <= 64, "check observation depth exceeds its bound")
        if type(value) is dict:
            if "arguments" in value:
                self.require(self.observation(value) in observations,
                             "check result lacks its exact retained raw probe")
            else:
                for child in value.values():
                    self.match_observations(child, observations, depth + 1)
        elif type(value) is list:
            for child in value:
                self.match_observations(child, observations, depth + 1)

    def pending_row(self, pending, reviewed, index):
        self.fields(pending["row"], ("target", "profile", "toolchain", "toolchain_digest", "compiler_artifact"))
        actual = pending["row"]
        self.require(pending["target"] == reviewed["target"] == actual["target"]
                     and pending["profile"] == reviewed["profile"] == actual["profile"], "pending row selection differs")
        chain = actual["toolchain"]
        self.fields(chain, ("release_version", "compiler", "core_catalog", "runtime", "reference_runner",
                            "private_bridge", "native_sdk", "rust_toolchain", "native_tools", "target_image", "profile_settings"))
        base = self.assembly.bases[actual["target"]]
        for name in ("release_version", "compiler", "core_catalog", "private_bridge"):
            self.require(chain[name] == base[name], "pending Toolchain semantic identity differs")
        self.require(chain["runtime"] == base["artifacts"]["runtime"]
                     and chain["reference_runner"] == base["artifacts"]["reference"]
                     and actual["compiler_artifact"] == base["artifacts"]["compiler"]
                     and chain["native_sdk"] is None and chain["rust_toolchain"] is None,
                     "pending Toolchain base roles differ")
        self.require(type(chain["native_tools"]) is list and len(chain["native_tools"]) == 1,
                     "pending Toolchain needs its one selected cc")
        self.fields(chain["native_tools"][0], ("key", "digest"))
        self.require(chain["native_tools"][0]["key"] == "cc", "pending native tool key differs")
        for kind, identity in (("native-tool", chain["native_tools"][0]["digest"]),
                               ("target-image", chain["target_image"]), ("profile-settings", chain["profile_settings"])):
            self.require(identity in index and index[identity]["kind"] == kind, "pending Toolchain object role differs")
        encoded = self.core["catalog_objects"].encode(chain, self.budget, MAX_JSON)
        try:
            self.budget.hash(len(encoded.data))
            self.require(hashlib.sha256(encoded.data).hexdigest() == self.identity(actual["toolchain_digest"]),
                         "pending Toolchain digest differs")
        finally:
            charge = encoded.charge
            encoded = None
            self.budget.release(charge)
        key = (actual["target"], actual["profile"])
        self.require(key not in self.assembly.pending, "pending row is repeated")
        self.budget.record(8192)
        row = self.core["catalog_assembly"].Row(**actual)
        self.assembly.pending[key] = row
        roots = [("semantic-sources", base["compiler"]), ("semantic-sources", base["core_catalog"]),
                 ("private-bridge", base["private_bridge"]),
                 ("standard-catalog", base["expected_standard_bundle_digest"]),
                 *(("artifact", identity) for identity in base["artifacts"].values()),
                 ("native-tool", chain["native_tools"][0]["digest"]),
                 ("target-image", chain["target_image"]), ("profile-settings", chain["profile_settings"])]
        edges = sum(len(item["references"]) for item in index.values())
        with self.budget.scratch(4096 + 768 * len(index) + 128 * edges):
            pending_edges = [(kind, identity, False) for kind, identity in roots]
            states = {}
            while pending_edges:
                kind, identity, leaving = pending_edges.pop()
                selected = index.get(identity)
                self.require(selected is not None and selected["kind"] == kind,
                             "one pending pack references a missing or foreign object")
                if leaving:
                    states[identity] = 2
                    continue
                state = states.get(identity, 0)
                self.require(state != 1, "one pending pack contains a reference cycle")
                if state == 2:
                    continue
                states[identity] = 1
                pending_edges.append((kind, identity, True))
                pending_edges.extend((edge["kind"], edge["digest"], False) for edge in selected["references"])
            self.require(len(states) == len(index), "one pending pack contains unreachable supplied objects")
            pending_edges = states = roots = None
        return row

    def replay_pack(self, selected, review, view, execution, bindings):
        filename = self.translated(selected["pending"]["file"], view["input_paths"])
        self.require(Path(filename).name == "pending.json", "reviewed pending path must name its fixed index")
        root = self.root(Path(filename).parent)
        raw, pending = self.stack.enter_context(self.document(root, "pending.json", MAX_PENDING, selected["pending"]))
        self.fields(pending, ("schema", "version", "status", "target", "profile", "provenance",
                              "base", "row", "objects", "checks", "inventories", "probes"))
        self.require(pending["schema"] == "rava.pending-host-qualification"
                     and type(pending["version"]) is int and pending["version"] == 1
                     and pending["status"] == "pending-review", "pending schema or status differs")
        index = self.load_objects(root, pending)
        row = self.pending_row(pending, selected, index)
        for name in self.core["catalog_assembly"].COMMON:
            self.require(pending["base"][name] == execution["platforms"][0]["semantic"][name],
                         "pending base and paired execution semantic identities differ")
        inventory = pending["inventories"]
        self.core["catalog_assembly"].ordered(inventory, lambda value: value["inventory"])
        self.require(len(inventory) <= 4096, "pending physical bindings exceed their bound")
        physical = self.core["catalog_publication"].PHYSICAL
        self.require(len(inventory) == sum(value["kind"] in physical for value in index.values()),
                     "pending physical bindings are incomplete")
        for item in inventory:
            self.fields(item, ("inventory", "root"))
            self.identity(item["inventory"])
            self.absolute(item["root"])
            self.require(item["inventory"] in index and index[item["inventory"]]["kind"] in physical,
                         "pending binding names a foreign physical object")
            previous = bindings.get(item["inventory"])
            self.require(previous is None or previous == item["root"], "physical inventory roots conflict across packs")
            if previous is None:
                self.budget.record(512)
                bindings[item["inventory"]] = item["root"]
        self.load_checks(root, pending, row, {**review, **selected}, execution)
        self.check_names(root, pending)
        self.budget.record(256)
        self.pack_names.append((root, pending))
        return root.canonical + "/pending.json"

    def physical_view(self, view, bindings):
        for override in view["artifact_roots"]:
            identity = override["inventory"]
            self.require(identity in bindings and self.assembly.objects.values[identity].kind == "artifact",
                         "physical translation must name an exact retained artifact")
            bindings[identity] = override["root"]
        # Only this host's artifact files are opened. Other target native roots
        # keep their original namespace and remain the other host's authority.
        base = self.assembly.bases[view["target"]]
        selected_artifacts = {*base["artifacts"].values(), *(row["inventory"] for row in view["artifact_roots"])}
        for identity in sorted(selected_artifacts):
            root = self.root(bindings[identity])
            original = self.assembly.objects.values[identity].data
            with self.budget.scratch(len(original) * 66 + 4096):
                value = self.core["canonical"]._json(original)
                for expected in value["files"]:
                    actual = root.capture_file(expected["path"])
                    self.require(actual == expected, "local artifact mapping differs from its exact physical inventory")
                value = None
        self.budget.record(1024 + 512 * len(bindings))
        return [{"inventory": identity, "root": root} for identity, root in sorted(bindings.items())]

    def publication_scope(self, destination, workspace, artifacts):
        """Keep output apart from concrete inputs and dedicated input trees."""
        # Broad tool/control capability roots may be '/' or the common FINAL
        # parent. Their captured entries define the input scope.
        with self.budget.scratch(16 * self.core["inventory"].MAX_PATH + 8192):
            destination = Path(destination)
            parent = destination.parent.resolve(strict=True)
            self.require(parent.is_dir(), "publication parent must be a directory")
            selected = parent / destination.name

            def disjoint(physical):
                physical = Path(physical)
                self.budget.compare(len(str(selected).encode()) + len(str(physical).encode()))
                self.require(selected != physical and not selected.is_relative_to(physical)
                             and not physical.is_relative_to(selected),
                             "publication overlaps a captured input or dedicated input tree")

            disjoint(Path(workspace).resolve(strict=True))
            for root, _ in self.pack_names:
                disjoint(root.canonical)
            for artifact in artifacts:
                disjoint(self.root(artifact).canonical)
            for root in self.roots.values():
                base = Path(root.canonical)
                for name in root.files:
                    disjoint(base / name)
                for name in root.aliases:
                    disjoint(base / name)
                for name in root._absent_directories:
                    disjoint(base / name)
                for search in root.searches.values():
                    for name in search["candidates"]:
                        disjoint(base / name)
            return selected

    def verify(self):
        for root, pending in self.pack_names:
            self.check_names(root, pending)
        for root in self.roots.values():
            root.verify(True)
        for root, pending in self.pack_names:
            self.check_names(root, pending)

    def run(self, filename, host, workspace, *, validate_only=False):
        review_raw, review, view = self.read_review(filename, host)
        self.require(Path(self.translated(review["workspace"], view["input_paths"])).resolve(strict=True)
                     == Path(workspace).resolve(strict=True), "replay workspace differs from reviewed modules")
        execution = self.execution(review, view)
        self.budget.record(4096)
        bindings = {}
        reports = []
        for selected in review["rows"]:
            reports.append(self.replay_pack(selected, review, view, execution, bindings))
        self.require(tuple(sorted(self.assembly.pending)) == ROWS, "replay did not restore exactly two macOS rows")
        inventories = self.physical_view(view, bindings)
        destination = Path(view["destination"])
        self.publication_scope(destination,
            self.translated(review["workspace"], view["input_paths"]),
            (bindings[identity] for identity, item in self.assembly.objects.values.items()
             if item.kind == "artifact"))
        self.verify()
        if not validate_only:
            self.core["catalog_publication"].publish(
                self.assembly, view["destination"], inventories, sorted(reports),
                selection={key: view[key] for key in ("target", "profile", "input_store")})
            self.verify()
        catalog = self.assembly.finish()
        try:
            self.budget.hash(len(catalog.data) + len(review_raw))
            result = {"schema": "rava.macos-retained-host-qualification-result", "version": 1,
                      "status": "validated" if validate_only else "published-awaiting-readback",
                      "source_commit": review["source_commit"],
                      "review": {"digest": hashlib.sha256(review_raw).hexdigest(), "length": len(review_raw)},
                      "catalog": {"digest": hashlib.sha256(catalog.data).hexdigest(), "length": len(catalog.data)},
                      "host": host, "destination": view["destination"],
                      "rows": [{"target": key[0], "profile": key[1], "qualification": value["qualification"]}
                               for key, value in sorted(self.assembly.rows.items())],
                      "budget": self.core["execution_io"].counters(self.budget)}
            return result
        finally:
            charge = catalog.charge
            catalog = None
            self.budget.release(charge)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--workspace", required=True)
    parser.add_argument("--review", required=True)
    parser.add_argument("--view", choices=("macos",), required=True)
    parser.add_argument("--metadata", type=int, default=256 * MAX_JSON)
    parser.add_argument("--validate-only", action="store_true")
    options = parser.parse_args(argv)
    core = modules(options.workspace)
    replay = Replay(core, options.metadata)
    try:
        result = replay.run(options.review, options.view, options.workspace,
                            validate_only=options.validate_only)
        encoded = core["catalog_objects"].encode(result, replay.budget, 64 * 1024)
        try:
            sys.stdout.buffer.write(encoded.data)
        finally:
            charge = encoded.charge
            encoded = result = None
            replay.budget.release(charge)
        return 0
    finally:
        replay.close()


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, KeyError, TypeError, RecursionError) as error:
        print("retained qualification replay failed: " + str(error)[:4096], file=sys.stderr)
        raise SystemExit(1)
