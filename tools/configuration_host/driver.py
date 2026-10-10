"""Capture explicitly targeted Clang stages against selected inventory roots."""
from __future__ import annotations
from dataclasses import dataclass
import hashlib
import json
import re
from .bounds import CaptureError
from .inventory import MAX_PATH, path
from .plans import command, driver_commands, requests

LIBRARIES = ("usr/lib", "usr/local/lib")
FRAMEWORKS = ("Library/Frameworks", "System/Library/Frameworks")
PATH_ROLES = {
    "resource": ("resource",), "sysroot": ("sysroot",),
    "library-search": ("sysroot", "library"),
    "framework-search": ("sysroot", "framework"),
}


@dataclass(frozen=True)
class Binding:
    root: object
    role: str


def _absolute(value):
    if not isinstance(value, str) or not value.startswith("/") or len(value.encode()) > MAX_PATH:
        raise CaptureError("native binding requires a bounded absolute path")
    path(value[1:], empty=True)
    return value


def _below(value, root):
    return value == root or (value.startswith(root) and (root == "/" or value[len(root):len(root)+1] == "/"))


def _one(arguments, option):
    places = [index for index, value in enumerate(arguments) if value == option]
    if len(places) != 1 or places[0] + 1 >= len(arguments):
        raise CaptureError("expanded native target selector is missing or repeated")
    return arguments[places[0] + 1]


def _target(target, compile, link):
    if len(compile) != 1 or len(link) != 1 or compile[0].count("-cc1") != 1:
        raise CaptureError("selected profile requires one compile and one link command")
    triple = _one(compile[0], "-triple")
    if target == "aarch64-apple-darwin":
        if not re.fullmatch(r"arm64-apple-macosx[0-9]+(?:\.[0-9]+){0,2}", triple):
            raise CaptureError("expanded compiler target differs from the selected target")
        if _one(link[0], "-arch") != "arm64" or _one(link[0], "-platform_version") != "macos":
            raise CaptureError("expanded linker target differs from the selected target")
        at = link[0].index("-platform_version")
        if at + 3 >= len(link[0]) or any(not re.fullmatch(r"[0-9]+(?:\.[0-9]+){0,2}", value) for value in link[0][at+2:at+4]):
            raise CaptureError("expanded linker platform versions are invalid")
        if link[0].count("-Z") != 1:
            raise CaptureError("expanded linker must suppress its implicit search directories")
    elif target == "aarch64-unknown-linux-gnu":
        if triple != target or _one(link[0], "-m") != "aarch64linux":
            raise CaptureError("expanded compiler or linker target differs from the selected target")
        if link[0].count("-nostdlib") != 1:
            raise CaptureError("expanded linker must suppress its implicit search directories")
    else:
        raise CaptureError("native driver target is unsupported")


class Driver:
    def __init__(self, bindings, tool_root, entry, sdk_root, resource_root,
                 target, profile, slots, private, probes, *, linker=None):
        budget = probes.budget
        if target not in ("aarch64-apple-darwin", "aarch64-unknown-linux-gnu"):
            raise CaptureError("selected target needs its controlled linker search policy")
        if profile not in ("development", "release") or not 1 <= len(bindings) <= 64:
            raise CaptureError("native profile or root count is unsupported")
        if any(binding.root.budget is not budget for binding in bindings):
            raise CaptureError("driver inputs require one shared capture ledger")
        with budget.scratch(24 * MAX_PATH + 4096):
            if len(slots) != 4 or set(slots) != {"source", "object", "runtime", "output"} or len(set(slots.values())) != 4:
                raise CaptureError("driver requires four distinct private file slots")
            if set(private) != {"home", "temporary", "tools"}:
                raise CaptureError("driver requires its three private environment bindings")
            for value in (*slots.values(), *private.values()):
                _absolute(value)
            if not slots["source"].endswith("/module.ll"):
                raise CaptureError("driver source slot retains the module.ll convention")
            if len({id(binding.root) for binding in bindings}) != len(bindings):
                raise CaptureError("driver root bindings must be unique")
            required = ((tool_root, "tool"), (sdk_root, "sysroot"), (resource_root, "resource"))
            if any(not any(v.root is root and v.role == role for v in bindings) for root, role in required):
                raise CaptureError("selected driver, SDK and resource roots need exact roles")
            if any(v.role not in {"tool", "sysroot", "resource", "library", "framework", "loader", "startup"} for v in bindings):
                raise CaptureError("native inventory root role is unsupported")
            path(entry)
            captured = tool_root.files.get(entry)
            if captured is None or not captured["executable"]:
                raise CaptureError("driver entry must be a captured executable")
            if target.endswith("linux-gnu"):
                path(linker)
                if not tool_root.files.get(linker, {}).get("executable"):
                    raise CaptureError("Linux linker must be a captured executable")
            elif linker is not None:
                raise CaptureError("explicit GNU linker is specific to the Linux profile")
            # Private strings, argv construction, mapping headers and the bounded
            # target-selector scan coexist during this retained producer's life.
            budget.record(4096 + 64 * MAX_PATH + 128 * len(bindings))
            self.bindings = tuple(bindings)
            self.tool, self.sdk, self.resource = tool_root, sdk_root, resource_root
            self.entry = entry
            self.linker = linker
            self.target, self.profile, self.probes = target, profile, probes
            self.slots, self.private = dict(slots), dict(private)
            self.reverse_slots = {value: key for key, value in slots.items()}
            self.executable = _absolute(tool_root.canonical.rstrip("/") + "/" + entry)
            self.environment = {"HOME": private["home"], "LANG": "C", "LC_ALL": "C",
                                "PATH": private["tools"],
                                "TMPDIR": private["temporary"], "TZ": "UTC"}
            if target.endswith("darwin"):
                self.environment["SDKROOT"] = sdk_root.canonical
            self._verify()

    def _verify(self):
        for binding in self.bindings:
            binding.root.verify(False)

    def _location(self, absolute, role=None, executable=False):
        budget = self.probes.budget
        with budget.scratch(12 * MAX_PATH + 1024):
            _absolute(absolute)
            best, base = None, None
            for binding in self.bindings:
                if executable and binding.root is not self.tool:
                    continue
                if self.target.endswith("linux-gnu") and not executable:
                    if binding.role == "tool" or (role and binding.role not in PATH_ROLES[role]):
                        continue
                for candidate in (binding.root.canonical, binding.root.selected):
                    if _below(absolute, candidate):
                        if base is None or len(candidate) > len(base):
                            best, base = binding, candidate
                        elif len(candidate) == len(base) and best.root is not binding.root:
                            raise CaptureError("native operand has ambiguous selected roots")
            if best is None:
                raise CaptureError("native operand is outside the selected roots")
            if role and best.role not in PATH_ROLES[role]:
                raise CaptureError("native directory operand uses the wrong inventory role")
            relative = absolute[len(base):].lstrip("/")
            canonical, kind = ("", "directory") if not relative else best.root.resolve(relative, role in ("library-search", "framework-search"))
            if role:
                if kind not in ("directory", "absent"):
                    raise CaptureError("native directory operand is not a directory")
                if role == "sysroot" and (best.root is not self.sdk or canonical):
                    raise CaptureError("driver sysroot differs from the selected SDK")
                if role == "resource" and (best.root is not self.resource or canonical):
                    raise CaptureError("driver resource directory differs from its selected root")
            elif kind != "file":
                raise CaptureError("native file operand requires a regular file")
            budget.record(256 + 6 * len(canonical.encode()))
            result = {"inventory": best.root, "path": canonical}
            if role:
                result["role"] = role
            return result

    def _file(self, absolute, executable=False):
        result = self._location(absolute, executable=executable)
        row = result["inventory"].capture_file(result["path"])
        if executable and (not row["executable"] or result["inventory"] is not self.tool):
            raise CaptureError("expanded executable requires the selected captured tool inventory")
        return result

    def _directory(self, absolute, role):
        return self._location(absolute, role)

    def _mapped(self, args):
        return command(args, self.reverse_slots, self._file, self._directory, self.probes.budget)

    def _expand(self, arguments):
        self._verify()
        try:
            result = self.probes.run((*arguments, "-###"), self.environment)
        finally:
            self._verify()
        result.require_success()
        if result.stdout:
            raise CaptureError("driver expansion emitted unexpected standard output")
        return driver_commands(result.stderr, self.probes.budget)

    def _argv(self, frameworks=False):
        common = (self.executable, "--no-default-config", "--target=" + self.target)
        compile = (*common, "-Wno-override-module", "-O0", "-x", "ir", "-c", self.slots["source"], "-o", self.slots["object"])
        link = [*common, self.slots["object"], self.slots["runtime"], "-o", self.slots["output"]]
        if self.target.endswith("linux-gnu"):
            link.extend(("-ldl", "-lpthread", "-lm", "-lrt", "-lutil",
                         "--ld-path=" + self.tool.canonical.rstrip("/") + "/" + self.linker,
                         "-Wl,-nostdlib"))
            if any(len(value.encode()) > MAX_PATH for value in (*compile, *link)):
                raise CaptureError("configured driver argument exceeds its text bound")
            return compile, tuple(link)
        link.extend(("-liconv", "-Wl,-Z"))
        for directory in LIBRARIES:
            link.append("-L" + self.sdk.canonical.rstrip("/") + "/" + directory)
        if frameworks:
            for directory in FRAMEWORKS:
                link.append("-F" + self.sdk.canonical.rstrip("/") + "/" + directory)
        if any(len(value.encode()) > MAX_PATH for value in (*compile, *link)):
            raise CaptureError("configured driver argument exceeds its text bound")
        return compile, tuple(link)

    def capture(self):
        budget = self.probes.budget
        self._verify()
        try:
            help_result = self.probes.run((self.executable, "--help"), self.environment)
        finally:
            self._verify()
        help_result.require_success()
        if help_result.stderr or not re.search(rb"(?:^|\s)--no-default-config(?:\s|$)", help_result.stdout):
            raise CaptureError("selected driver must document explicit configuration-file suppression")
        if self.target.endswith("linux-gnu"):
            selected_linker = self.tool.canonical.rstrip("/") + "/" + self.linker
            try:
                linker_help = self.probes.run((selected_linker, "--help"), self.environment)
            finally:
                self._verify()
            linker_help.require_success()
            if linker_help.stderr or not re.search(rb"(?:^|\s)-nostdlib(?:\s|$)", linker_help.stdout):
                raise CaptureError("selected linker must document explicit search suppression")
        compile_args, link_args = self._argv()
        compile, link = self._expand(compile_args), self._expand(link_args)
        _target(self.target, compile, link)
        queries = requests(link[0], budget)
        frameworks = any("framework" in query for query in queries)
        linux = self.target.endswith("linux-gnu")
        if linux and frameworks:
            raise CaptureError("Linux profile does not accept framework operands")
        if frameworks:
            _, link_args = self._argv(True)
            final = self._expand(link_args)
            _target(self.target, compile, final)
            expected = tuple("-F" + self.sdk.canonical.rstrip("/") + "/" + value for value in FRAMEWORKS)
            if tuple(value for value in final[0] if value not in expected) != link[0] or any(final[0].count(value) != 1 for value in expected):
                raise CaptureError("framework search expansion changed other driver arguments")
            link = final
        mapped_compile, mapped_link = self._mapped(compile[0]), self._mapped(link[0])
        if linux and mapped_link["executable"] != {"inventory": self.tool, "path": self.linker}:
            raise CaptureError("expanded linker differs from the selected captured linker")
        searches = []
        for arg in mapped_link["arguments"]:
            value = arg.get("inventory_directory", arg.get("prefixed_directory"))
            if value and value["role"] in ("library-search", "framework-search"):
                searches.append(value)
        expected = [("library-search", value) for value in LIBRARIES]
        if frameworks:
            expected.extend(("framework-search", value) for value in FRAMEWORKS)
        if linux:
            if not searches or any(v["role"] != "library-search" for v in searches):
                raise CaptureError("Linux profile requires explicit library searches only")
        elif [(v["role"], v["path"]) for v in searches] != expected or any(v["inventory"] is not self.sdk for v in searches):
            raise CaptureError("expanded search directories differ from the selected profile")
        sdk_seeds = []
        link_seeds = []
        if linux:
            for argument in mapped_link["arguments"]:
                value = argument.get("inventory_path", argument.get("prefixed_path"))
                if value and value["inventory"] is not self.tool:
                    budget.record(256)
                    link_seeds.append({"inventory": value["inventory"], "path": value["path"]})
        for query in queries:
            found = False
            for directory in searches:
                if ("framework" in query) != (directory["role"] == "framework-search"):
                    continue
                root = directory["inventory"]
                row = root.capture_search(directory["path"], query)
                for candidate in row["candidates"]:
                    with budget.scratch(12 * MAX_PATH + 1024):
                        paths = (candidate,)
                        if "framework" in query:
                            stem = query["framework"]
                            paths = tuple(value for suffix in (stem + ".tbd", stem)
                                          for value in root.capture_search(candidate, {"file": suffix})["candidates"])
                        for pathname in paths:
                            captured = root.capture_file(pathname)
                            if linux:
                                budget.record(256)
                                link_seeds.append({"inventory": root, "path": captured["path"]})
                                found = True
                                continue
                            if captured["path"].endswith(".tbd"):
                                budget.record(64)
                                sdk_seeds.append(captured["path"])
                                found = True
                            elif "framework" in query or captured["path"].endswith((".a", ".dylib")):
                                found = True
            if not found:
                raise CaptureError("native request has no supported captured library candidate")
        budget.record(1024 + 16 * len(sdk_seeds))
        environment = [
            {"name": key, "value": {"private_directory": role}}
            for key, role in (("HOME", "home"), ("PATH", "tools"), ("TMPDIR", "temporary"))]
        environment.extend({"name": key, "value": {"literal": value}}
                           for key, value in (("LANG", "C"), ("LC_ALL", "C"), ("TZ", "UTC")))
        if not linux:
            environment.append({"name": "SDKROOT", "value": {"inventory_path": {"inventory": self.sdk, "path": ""}}})
        environment.sort(key=lambda value: value["name"])
        settings = {"schema": "rava.profile-settings", "version": 1, "target": self.target, "profile": self.profile,
                    "compile": {"tool": "cc", "arguments": self._mapped(compile_args)["arguments"]},
                    "link": {"tool": "cc", "arguments": self._mapped(link_args)["arguments"]},
                    "driver_commands": [{"stage": "compile", "commands": [mapped_compile]},
                                        {"stage": "link", "commands": [mapped_link]}],
                    "environment": environment, "native_abi": 1,
                    "llvm": {"source_filename": "rava", "debug": "none"}, "path_remapping": []}
        self._verify()
        return CapturedDriver(self, settings, tuple(sdk_seeds), tuple(link_seeds))


@dataclass(frozen=True)
class CapturedDriver:
    driver: Driver
    settings: dict
    sdk_seeds: tuple[str, ...]
    link_seeds: tuple[dict, ...] = ()

    def canonical_settings(self, inventories):
        """Bind completed borrowed inventory records to their calculated hashes."""
        from configuration_catalog import _canonical
        budget = self.driver.probes.budget
        budget.record(256 + 96 * len(self.driver.bindings))
        digests = {}
        for binding in self.driver.bindings:
            root = binding.root
            value = inventories.get(root)
            if not isinstance(value, dict) or value.get("target") != self.driver.target:
                raise CaptureError("completed inventory is missing or has a different target")
            wanted = "rava.native-tool-inventory" if binding.role == "tool" else "rava.tool-data-inventory"
            if value.get("schema") != wanted or value.get("version") != 1 or (binding.role != "tool" and value.get("role") != binding.role):
                raise CaptureError("completed inventory has a different schema or role")
            if binding.role == "tool" and (value.get("key") != "cc" or value.get("entry") != self.driver.entry):
                raise CaptureError("completed tool identity differs from the selected driver")
            # JSON emits at most two six-byte UTF-16 escapes per scalar.
            # Measure that bound before allocating any encoded query key.
            query_scratch = sum(512 + 12 * len(next(iter(row["query"].values())))
                                for row in root.searches.values())
            with budget.scratch(128 * (len(root.files) + len(root.aliases) + len(root.searches)) + query_scratch + 64 * 1024):
                if value.get("files") != [root.files[name] for name in sorted(root.files)]:
                    raise CaptureError("completed inventory differs from captured file rows")
                if binding.role != "tool":
                    if value.get("aliases") != [root.aliases[name] for name in sorted(root.aliases)] or value.get("searches") != sorted(root.searches.values(), key=lambda row: (row["directory"], _canonical(row["query"]))):
                        raise CaptureError("completed inventory differs from captured namespace rows")
                digest, length = hashlib.sha256(), 0
                for chunk in json.JSONEncoder(ensure_ascii=True, sort_keys=True, separators=(",", ":")).iterencode(value):
                    chunk = re.sub(r'(\\+)u007f', lambda match: match[1][:-1] + '\x7f' if len(match[1]) % 2 else match[0], chunk)
                    encoded = chunk.encode()
                    length += len(encoded)
                    if length > 64 * 1024 * 1024 or len(encoded) > 32 * 1024:
                        raise CaptureError("completed inventory encoding exceeds its capture bounds")
                    budget.hash(len(encoded))
                    digest.update(encoded)
                budget.hash(1)
                digest.update(b"\n")
                digests[root] = digest.hexdigest()
        # These settings have a fixed container depth. Root objects appear only
        # at inventory references, and strings are shared with admitted inputs.
        def count(value):
            if isinstance(value, dict): return 128 + 96 * len(value) + sum(count(v) for v in value.values())
            if isinstance(value, list): return 64 + 16 * len(value) + sum(count(v) for v in value)
            return 0
        budget.reserve(count(self.settings))
        def bind(value):
            if isinstance(value, dict): return {key: digests[item] if key == "inventory" else bind(item) for key, item in value.items()}
            if isinstance(value, list): return [bind(item) for item in value]
            return value
        self.driver._verify()
        return bind(self.settings)
