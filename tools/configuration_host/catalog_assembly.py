"""Compose retained base releases and captured host records into catalog rows."""
from __future__ import annotations

from dataclasses import dataclass
import hashlib
import re

from configuration_catalog import TARGETS, _canonical
from .bounds import CaptureError
from .catalog_objects import Objects, digest, encode
from .inventory import path

COMMON = ("release_version", "compiler", "core_catalog", "private_bridge",
          "expected_standard_bundle_digest")
CHECKS = frozenset(("compiler-identity", "reference", "native", "standard",
                    "relocation", "tool-closure", "environment"))
ROLES = frozenset(("sysroot", "resource", "library", "framework", "loader", "startup"))
KEY = re.compile(r"[a-z][a-z0-9-]{0,63}\Z")


def fields(value, names):
    if type(value) is not dict or len(value) != len(names) or any(name not in value for name in names):
        raise CaptureError("catalog producer record fields differ")


def tagged(value, schema):
    if value.get("schema") != schema or type(value.get("version")) is not int or value["version"] != 1:
        raise CaptureError("catalog producer schema or version differs")


def ordered(rows, key):
    if type(rows) is not list or len(rows) > 65_536:
        raise CaptureError("catalog producer collection exceeds its bound")
    previous = None
    for row in rows:
        try:
            selected = key(row)
        except (TypeError, KeyError) as error:
            raise CaptureError("catalog producer row shape differs") from error
        if previous is not None and selected <= previous:
            raise CaptureError("catalog producer rows must be sorted and unique")
        previous = selected


def files(rows):
    ordered(rows, lambda row: row["path"])
    for row in rows:
        fields(row, ("path", "length", "digest", "executable"))
        path(row["path"])
        digest(row["digest"])
        if (type(row["length"]) is not int or not 0 <= row["length"] < 1 << 64
                or type(row["executable"]) is not bool):
            raise CaptureError("catalog file length or executable mode is invalid")



def searches(rows, budget):
    if type(rows) is not list or len(rows) > 65_536:
        raise CaptureError("catalog search collection exceeds its bound")
    for row in rows:
        fields(row, ("directory", "query", "candidates"))
        path(row["directory"], empty=True)
        query = row["query"]
        if type(query) is not dict or len(query) != 1:
            raise CaptureError("native data search needs one query")
        tag, value = next(iter(query.items()))
        if tag not in ("file", "library", "framework"):
            raise CaptureError("native data search query is unsupported")
        path(value)
        if "/" in value or len(value.encode()) > 255:
            raise CaptureError("native data search name exceeds its component bound")
    # Root.record uses canonical JSON query bytes. Two adjacent <=255-byte
    # names, escaped encoding buffers and comparison tuples fit this scratch.
    with budget.scratch(16 * 1024):
        ordered(rows, lambda row: (row["directory"], _canonical(row["query"])))


def _tool_files(driver, loader):
    """Reuse the caller-admitted complete sorted Loader table without copying it."""
    if (loader.root is not driver.tool or loader.record["role"] != "loader"
            or len(loader.record["files"]) != len(driver.tool.files)):
        raise CaptureError("selected loader must mirror the complete native tool file inventory")
    for row in loader.record["files"]:
        if driver.tool.files.get(row["path"]) != row:
            raise CaptureError("selected loader must mirror the complete native tool file inventory")
    if len(loader.record["aliases"]) != len(driver.tool.aliases):
        raise CaptureError("selected loader must retain the captured tool namespace")
    captured_queries = 0
    for row in loader.record["searches"]:
        tag, value = next(iter(row["query"].items()))
        original = driver.tool.searches.get((row["directory"],tag,value))
        if original is not None:
            if original != row:
                raise CaptureError("selected loader search differs from captured namespace")
            captured_queries += 1
    if captured_queries != len(driver.tool.searches):
        raise CaptureError("selected loader must retain the captured tool namespace")
    return loader.record["files"]


def _base_references(value):
    return (("semantic-sources", value["compiler"]),
            ("semantic-sources", value["core_catalog"]),
            ("private-bridge", value["private_bridge"]),
            ("standard-catalog", value["expected_standard_bundle_digest"]))


@dataclass(frozen=True)
class Data:
    """An already-admitted role record with its still-pinned physical root."""
    root: object
    record: dict


@dataclass(frozen=True)
class Row:
    target: str
    profile: str
    toolchain: dict
    toolchain_digest: str
    compiler_artifact: str


class Assembly:
    def __init__(self, budget):
        self.objects = Objects(budget)
        budget.reserve(4096)
        self.budget, self.bases, self.rows, self.pending = budget, {}, {}, {}
        self.common = None

    def base(self, index, records):
        """Import caller-admitted (kind, original bytes, decoded value) records."""
        fields(index, ("schema", "version", "target", *COMMON, "language_profile", "artifacts", "objects"))
        tagged(index, "rava.base-release-inputs")
        target = index["target"]
        if target not in TARGETS or target in self.bases:
            raise CaptureError("base release target is unsupported or repeated")
        fields(index["artifacts"], ("compiler", "reference", "runtime"))
        for key in ("compiler", "core_catalog", "private_bridge", "expected_standard_bundle_digest"):
            digest(index[key])
        for identity in index["artifacts"].values():
            digest(identity)
        common = {key: index[key] for key in (*COMMON, "language_profile")}
        if self.common is not None and self.common != common:
            raise CaptureError("paired base release semantic identities differ")
        ordered(index["objects"], lambda row: row["digest"])
        if len(index["objects"]) > 7 or len(records) != len(index["objects"]):
            raise CaptureError("base release object set differs")
        for row in index["objects"]:
            fields(row, ("digest", "kind", "length"))
            digest(row["digest"])
            supplied = records.get(row["digest"])
            if supplied is None:
                raise CaptureError("base release object is absent")
            kind, original, value = supplied
            if kind != row["kind"] or type(original) is not bytes or len(original) != row["length"]:
                raise CaptureError("base release object role or bytes differ")
            if kind == "semantic-sources":
                if row["digest"] not in (index["compiler"], index["core_catalog"]):
                    raise CaptureError("base semantic object is unrelated")
                references = ()
            elif kind == "private-bridge" and row["digest"] == index["private_bridge"]:
                references = ()
            elif kind == "standard-catalog" and row["digest"] == index["expected_standard_bundle_digest"]:
                if (value.get("bridge_digest") != index["private_bridge"]
                        or value.get("toolchain_version") != index["release_version"]
                        or value.get("language_profile") != index["language_profile"]):
                    raise CaptureError("base Standard identity differs")
                references = (("private-bridge", index["private_bridge"]),)
            elif kind == "artifact":
                fields(value, ("schema", "version", *COMMON, "target", "role", "entry", "files"))
                tagged(value, "rava.base-artifact-inventory")
                role = value["role"]
                if (role not in index["artifacts"] or index["artifacts"][role] != row["digest"]
                        or value["target"] != target or any(value[key] != index[key] for key in COMMON)):
                    raise CaptureError("base artifact identity or role differs")
                files(value["files"])
                wanted = "bin/librava_runtime.a" if role == "runtime" else "bin/rava"
                if (len(value["files"]) != 1 or value["files"][0]["path"] != wanted
                        or value["files"][0]["executable"] != (role != "runtime")
                        or value["entry"] != (None if role == "runtime" else {"path": wanted, "mode": role})):
                    raise CaptureError("base artifact payload or entry differs")
                references = _base_references(index)
            else:
                raise CaptureError("base release object kind or identity differs")
            identity = self.objects.add(kind, value, references)
            if identity != row["digest"] or self.objects.values[identity].data != original:
                raise CaptureError("base release preimage is not the exact canonical object")
        for kind, identity in (*_base_references(index),
                               *(("artifact", index["artifacts"][role]) for role in ("compiler", "reference", "runtime"))):
            record = self.objects.values.get(identity)
            if record is None or record.kind != kind:
                raise CaptureError("base release references an absent object")
        compiler = records[index["artifacts"]["compiler"]][2]
        reference = records[index["artifacts"]["reference"]][2]
        if compiler["files"] != reference["files"]:
            raise CaptureError("reference and compiler artifacts differ")
        self.budget.reserve(2048)
        self.common = common
        self.bases[target] = index

    def captured_row(self, captured, data, facts, prerequisites):
        """Bind a completed driver to exact role inventories and measured facts.

        All input records and their borrowed rows already belong to the capture's
        shared ledger. Each data key supplies a Data(root, record). Supplemental
        roles can share a pinned root; the driver's primary role remains exact.
        """
        driver = captured.driver
        if driver.profile not in ('development', 'release'):
            raise CaptureError("catalog profile is unsupported")
        if driver.probes.budget is not self.budget:
            raise CaptureError("catalog capture requires its shared admission ledger")
        base = self.bases.get(driver.target)
        if base is None or (driver.target, driver.profile) in self.pending:
            raise CaptureError("catalog row needs one imported target and a new profile")
        if not 1 <= len(data) <= 64 or "loader" not in data:
            raise CaptureError("catalog capture needs its selected loader inventory")
        self.budget.reserve(8192 + 1024 * len(data) + 512 * len(prerequisites))
        inventories, identities = {}, {}
        for key in sorted(data):
            if type(key) is not str or KEY.fullmatch(key) is None:
                raise CaptureError("native data key is invalid")
            item = data[key]
            if not any(binding.root is item.root for binding in driver.bindings):
                raise CaptureError("native data root is outside the selected capture")
            value = item.record
            fields(value, ("schema", "version", "target", "role", "files", "aliases", "searches"))
            tagged(value, "rava.tool-data-inventory")
            if value["target"] != driver.target or value["role"] not in ROLES or item.root.budget is not self.budget:
                raise CaptureError("native data target, role or ledger differs")
            files(value["files"])
            ordered(value["aliases"],lambda row: row["path"])
            searches(value["searches"], self.budget)
            for file in value["files"]:
                if item.root.files.get(file["path"]) != file:
                    raise CaptureError("native data file differs from its captured root")
            for alias in value["aliases"]:
                if item.root.aliases.get(alias["path"]) != alias:
                    raise CaptureError("native data alias differs from its captured root")
            if any(binding.root is item.root and binding.role == value["role"] for binding in driver.bindings):
                if item.root in inventories:
                    raise CaptureError("native primary root has multiple role inventories")
                inventories[item.root] = value
            identities[key] = self.objects.add("tool-data", value)
        loader = data["loader"]
        tool_files = _tool_files(driver, loader)
        tool = {"schema": "rava.native-tool-inventory", "version": 1,
                "target": driver.target, "key": "cc", "entry": driver.entry,
                "files": tool_files,
                "data": [{"key": key, "inventory": identities[key]} for key in sorted(data)]}
        tool_digest = self.objects.add("native-tool", tool,
                                       tuple(("tool-data", identities[key]) for key in sorted(data)))
        inventories[driver.tool] = tool
        settings = captured.canonical_settings(inventories)
        settings_refs = []
        allowed = {tool_digest, *identities.values()}

        def references(value):
            if type(value) is dict:
                for key, child in value.items():
                    if key == "inventory":
                        if child not in allowed:
                            raise CaptureError("native profile uses an unrelated inventory")
                        if child not in settings_refs:
                            settings_refs.append(child)
                    else:
                        references(child)
            elif type(value) is list:
                for child in value:
                    references(child)

        references(settings)
        settings_digest = self.objects.add("profile-settings", settings,
            tuple((self.objects.values[identity].kind, identity) for identity in sorted(settings_refs)))
        fields(facts, ("architecture", "os", "abi", "image"))
        fields(facts["os"], ("name", "version", "build"))
        fields(facts["abi"], ("family", "version"))
        if facts["architecture"] != "aarch64":
            raise CaptureError("target architecture differs")
        wanted_os, wanted_abi = ("macos", "darwin") if driver.target.endswith("darwin") else ("linux", "gnu")
        if facts["os"]["name"] != wanted_os or facts["abi"]["family"] != wanted_abi:
            raise CaptureError("target OS or ABI family differs")
        if facts["image"] is not None:
            fields(facts["image"], ("kind", "digest"))
            if facts["image"]["kind"] != "oci":
                raise CaptureError("target container identity kind differs")
            digest(facts["image"]["digest"])
        ordered(prerequisites, lambda row: row["key"])
        bound = []
        for prerequisite in prerequisites:
            fields(prerequisite, ("key", "kind", "names", "version", "inventory"))
            key = prerequisite["inventory"]
            item = data.get(key)
            if (item is None or prerequisite["kind"] not in ("library", "framework", "loader", "startup")
                    or prerequisite["kind"] != item.record["role"] or not item.record["files"]):
                raise CaptureError("target prerequisite needs its exact captured role")
            if prerequisite["key"] in ("loader", "loader-absence") and key != "loader":
                raise CaptureError("target loader prerequisite must use the selected loader")
            ordered(prerequisite["names"], lambda name: name)
            if not prerequisite["names"]:
                raise CaptureError("target prerequisite needs observed names")
            bound.append({**prerequisite, "inventory": identities[key]})
        sdk = inventories.get(driver.sdk)
        if sdk is None:
            raise CaptureError("target image needs the driver's selected sysroot")
        sdk_digest = next(identities[key] for key, item in data.items() if item.record is sdk)
        image = {"schema": "rava.target-image", "version": 1, "target": driver.target,
                 **facts, "sysroot": sdk_digest, "prerequisites": bound}
        image_digest = self.objects.add("target-image", image,
            tuple(("tool-data", identity) for identity in sorted({sdk_digest, *(row["inventory"] for row in bound)})))
        chain = {"release_version": base["release_version"], "compiler": base["compiler"],
                 "core_catalog": base["core_catalog"], "runtime": base["artifacts"]["runtime"],
                 "reference_runner": base["artifacts"]["reference"], "private_bridge": base["private_bridge"],
                 "native_sdk": None, "rust_toolchain": None,
                 "native_tools": [{"key": "cc", "digest": tool_digest}],
                 "target_image": image_digest, "profile_settings": settings_digest}
        encoded = encode(chain, self.budget)
        try:
            self.budget.hash(len(encoded.data))
            identity = hashlib.sha256(encoded.data).hexdigest()
        finally:
            charge = encoded.charge
            del encoded
            self.budget.release(charge)
        row = Row(driver.target, driver.profile, chain, identity, base["artifacts"]["compiler"])
        self.pending[(row.target, row.profile)] = row
        return row

    def qualify(self, row, outcomes, maintainer, reviewer):
        """Retain seven actual check records tied to this exact row identity."""
        if set(outcomes) != CHECKS:
            raise CaptureError("qualification requires all seven exact check keys")
        if (type(maintainer) is not str or not maintainer or type(reviewer) is not str
                or not reviewer):
            raise CaptureError("qualification needs maintainer and reviewer identities")
        if (row.target, row.profile) in self.rows:
            raise CaptureError("catalog target/profile row is repeated")
        if self.pending.get((row.target, row.profile)) is not row:
            raise CaptureError("qualification requires this assembly's captured row")
        encoded_chain = encode(row.toolchain, self.budget)
        try:
            self.budget.hash(len(encoded_chain.data))
            if hashlib.sha256(encoded_chain.data).hexdigest() != row.toolchain_digest:
                raise CaptureError("captured toolchain changed before qualification")
        finally:
            charge = encoded_chain.charge
            del encoded_chain
            self.budget.release(charge)
        self.budget.reserve(8192)
        checks = []
        for key in sorted(CHECKS):
            outcome = outcomes[key]
            fields(outcome, ("schema", "version", "target", "profile", "key", "status",
                             "toolchain_digest", "compiler_artifact", "details"))
            tagged(outcome, "rava.host-qualification-check")
            if (outcome["target"] != row.target or outcome["profile"] != row.profile
                    or outcome["key"] != key or outcome["status"] != "passed"
                    or outcome["toolchain_digest"] != row.toolchain_digest
                    or outcome["compiler_artifact"] != row.compiler_artifact):
                raise CaptureError("qualification evidence is failed or belongs to another row")
            encoded = encode(outcome, self.budget, self.budget.limits.evidence)
            try:
                identity = self.objects.evidence(encoded.data)
            finally:
                charge = encoded.charge
                del encoded
                self.budget.release(charge)
            checks.append({"key": key, "evidence_digest": identity})
        qualification = {"schema": "rava.toolchain-qualification", "version": 1,
                         "target": row.target, "profile": row.profile,
                         "toolchain_digest": row.toolchain_digest, "compiler_artifact": row.compiler_artifact,
                         "checks": checks, "maintainer": maintainer, "reviewer": reviewer}
        identity = self.objects.add("qualification", qualification,
                                    tuple(("evidence", check["evidence_digest"]) for check in checks))
        self.rows[(row.target, row.profile)] = {"target": row.target, "profile": row.profile,
                                               "toolchain": row.toolchain, "qualification": identity}
        return identity

    def finish(self):
        with self.budget.scratch(8192):
            return self._finish()

    def _finish(self):
        if (not self.rows or len(self.rows) > 4 or set(self.pending) != set(self.rows)
                or set(self.bases) != {key[0] for key in self.rows}):
            raise CaptureError("catalog requires qualified rows for its exact release targets")
        roots = list(_base_references(self.common))
        releases = []
        for target, base in sorted(self.bases.items()):
            releases.append({"target": target, "compiler_artifact": base["artifacts"]["compiler"]})
            roots.append(("artifact", base["artifacts"]["compiler"]))
        for row in self.rows.values():
            chain = row["toolchain"]
            encoded = encode(chain, self.budget)
            try:
                self.budget.hash(len(encoded.data))
                if hashlib.sha256(encoded.data).hexdigest() != self.pending[(row["target"],row["profile"])].toolchain_digest:
                    raise CaptureError("qualified toolchain changed before publication")
            finally:
                charge = encoded.charge
                del encoded
                self.budget.release(charge)
            roots.extend((("artifact", chain["runtime"]), ("artifact", chain["reference_runner"]),
                          ("native-tool", chain["native_tools"][0]["digest"]),
                          ("target-image", chain["target_image"]),
                          ("profile-settings", chain["profile_settings"]),
                          ("qualification", row["qualification"])))
        self.objects.closure(tuple(roots))
        before = self.budget.retained
        index = self.objects.index()
        index_charge = self.budget.retained - before
        catalog = {"schema": "rava.toolchain-catalog", "version": 1, **self.common,
                   "releases": releases, "rows": [self.rows[key] for key in sorted(self.rows)],
                   "objects": index}
        try:
            return encode(catalog, self.budget, 1024 * 1024)
        finally:
            del catalog, index
            self.budget.release(index_charge)
