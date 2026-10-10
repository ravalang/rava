"""Independent canonical byte/hash fixtures for the checked Configuration boundary."""
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent
OBJECTS = {}
VERSION = "0.1.0-rc.1"
LANGUAGE = "fixture-profile"


def encoded(value):
    return (json.dumps(value, ensure_ascii=True, sort_keys=True, separators=(",", ":")) + "\n").encode()


def digest(value):
    return hashlib.sha256(value).hexdigest()


def add(kind, value):
    data = value if isinstance(value, bytes) else encoded(value)
    identity = digest(data)
    prior = OBJECTS.setdefault(identity, (kind, data))
    assert prior == (kind, data)
    return identity


def file(path, executable=False):
    content = ("fixture payload for " + path).encode()
    return {"path": path, "length": len(content), "digest": digest(content), "executable": executable}


def tagged(schema, **fields):
    return {"schema": schema, "version": 1, **fields}


compiler = add("semantic-sources", {"schema": 1, "sources": [{"path": "compiler.rs", "bytes": 8, "sha256": digest(b"compiler")}]})
core = add("semantic-sources", {"schema": 1, "sources": [{"path": "core.rs", "bytes": 4, "sha256": digest(b"core")}]})
unicode = digest(b"unicode fixture")
bridge = add("private-bridge", {"bridge_schema": 2, "dependencies": [], "signature_table": {"bridge_schema": 2, "modules": []}, "sources": [{"path": "bridge.rs", "bytes": 6, "sha256": digest(b"bridge")}], "unicode_data_manifest_digest": unicode})
standard = add("standard-catalog", {"bridge_digest": bridge, "catalog_schema": 1, "language_profile": LANGUAGE, "modules": [{"bytes": 22, "dependencies": [], "domain": "Rava.Fixture", "path": "Rava/Fixture.rava", "sha256": digest(b"domain Rava.Fixture\n")}], "toolchain_version": VERSION, "unicode_data_manifest_digest": unicode, "unicode_profile": "16.0.0"})
common = {"release_version": VERSION, "compiler": compiler, "core_catalog": core, "private_bridge": bridge, "expected_standard_bundle_digest": standard}
checks = [{"key": k, "evidence_digest": add("evidence", ("passed fixture check: " + k + "\n").encode())} for k in sorted(["compiler-identity", "reference", "native", "standard", "relocation", "tool-closure", "environment"])]
releases, rows = [], []
for target in ["aarch64-apple-darwin", "aarch64-unknown-linux-gnu"]:
    mac = target.endswith("darwin")
    artifacts = {}
    for role in ["compiler", "reference", "runtime"]:
        path = "bin/librava_runtime.a" if role == "runtime" else "bin/rava"
        artifacts[role] = add("artifact", tagged("rava.base-artifact-inventory", **common, target=target, role=role, entry=None if role == "runtime" else {"path": path, "mode": role}, files=[file(path, role != "runtime")]))
    releases.append({"target": target, "compiler_artifact": artifacts["compiler"]})
    tool_files = [file("bin/cc", True), file("bin/ld", True)]
    cache_directory = "System/Volumes/Preboot/Cryptexes/OS/System/Library/dyld"
    cache_base = "dyld_shared_cache_arm64e"
    if mac:
        tool_files = [file(cache_directory + "/" + cache_base), *tool_files]
    data = {}
    for role in ["sysroot", "resource", "library", "framework", "loader", "startup"]:
        files = [] if role == "resource" else [file("lib/" + role)]
        if role == "loader":
            files = tool_files
        searches = []
        if role == "loader" and not mac:
            searches = [{"directory":"etc","query":{"file":name},"candidates":[]}
                        for name in ["ld.so.cache", "ld.so.preload"]]
        if role == "loader" and mac:
            names = [cache_base, cache_base+'.atlas', cache_base+'.map']
            names += [f'{cache_base}.{i:02}{suffix}' for i in range(1,100)
                      for suffix in ['', '.dylddata', '.dyldreadonly', '.dyldlinkedit']]
            searches = [{"directory":cache_directory,"query":{"file":name},
                         "candidates":[cache_directory+'/'+name] if name == cache_base else []}
                        for name in sorted(names)]
            searches.append({"directory":"usr/lib","query":{"file":"optional.dylib"},"candidates":[]})
        if role == "sysroot" and mac:
            files += [file("usr/lib/libSystem.tbd"), file("usr/lib/libiconv.tbd")]
            searches = [{"directory": directory, "query": {"library": name},
                         "candidates": ["usr/lib/lib"+name+".tbd"] if directory == "usr/lib" else []}
                        for directory in ["usr/lib", "usr/local/lib"] for name in ["System", "iconv"]]
        if role == "library" and not mac:
            searches = [{"directory":"lib","query":{"file":"library"},"candidates":["lib/library"]}]
        data[role] = add("tool-data", tagged("rava.tool-data-inventory", target=target, role=role,
            aliases=[{"kind":"file","path":"current-sysroot","target":"lib/sysroot"}] if role == "sysroot" else [],
            searches=searches, files=files))
    tool = add("native-tool", tagged("rava.native-tool-inventory", target=target, key="cc", entry="bin/cc", files=tool_files, data=[{"key": k, "inventory": v} for k, v in sorted(data.items())]))
    prerequisites = [{"key": k, "kind": k, "names": ["/usr/lib/libSystem.B.dylib" if mac and k == "loader" else "logical-" + k], "version": None if k == "loader" else "1", "inventory": data[k]} for k in ["framework", "library", "loader", "startup"]]
    if mac:
        prerequisites.append({"key":"loader-absence","kind":"loader","names":["/usr/lib/optional.dylib"],"version":None,"inventory":data["loader"]})
        prerequisites.sort(key=lambda p:p["key"])
    image = add("target-image", tagged("rava.target-image", target=target, architecture="aarch64", os={"name": "macos" if mac else "linux", "version": "fixture", "build": "fixture-build"}, abi={"family": "darwin" if mac else "gnu", "version": "fixture"}, sysroot=data["sysroot"], prerequisites=prerequisites, image=None if mac else {"kind": "oci", "digest": digest(b"fixture OCI")}))
    for profile in ["development", "release"]:
        compile_args = [{"literal": s} for s in ["--no-default-config", "--target="+target, "-Wno-override-module", "-O0", "-x", "ir", "-c"]] + [{"slot": "source"}, {"literal": "-o"}, {"slot": "object"}]
        link_args = [{"literal":"--no-default-config"}, {"literal":"--target="+target}, {"slot": "object"}, {"slot": "runtime"}, {"literal": "-o"}, {"slot": "output"}] + [{"literal": s} for s in (["-liconv"] if mac else ["-ldl", "-lpthread", "-lm", "-lrt", "-lutil"])]
        env = {"HOME": {"private_directory": "home"}, "LANG": {"literal": "C"}, "LC_ALL": {"literal": "C"}, "PATH": {"private_directory": "tools"}, "TMPDIR": {"private_directory": "temporary"}, "TZ": {"literal": "UTC"}}
        if mac:
            env["SDKROOT"] = {"inventory_path": {"inventory": data["sysroot"], "path": ""}}
        sdk_searches = [{"prefixed_directory":{"prefix":"-L","inventory":data["sysroot"],"path":path,"role":"library-search"}}
                        for path in ["usr/lib","usr/local/lib"]]
        if mac:
            link_args += [{"literal":"-Wl,-Z"}, *sdk_searches]
        else:
            link_args += [{"prefixed_path":{"prefix":"--ld-path=","inventory":tool,"path":"bin/ld"}}, {"literal":"-Wl,-nostdlib"}]
        expanded_compile = [{"slot":"source"}, {"literal":"-o"}, {"slot":"object"},
            {"prefixed_path":{"prefix":"--fixture=","inventory":data["sysroot"],"path":"lib/sysroot"}},
            {"literal":"-isysroot"}, {"inventory_directory":{"inventory":data["sysroot"],"path":"","role":"sysroot"}},
            {"prefixed_directory":{"prefix":"-resource-dir=","inventory":data["resource"],"path":"","role":"resource"}},
            {"literal":"-cc1"}, {"literal":"-triple"}, {"literal":"arm64-apple-macosx27.0.0" if mac else target}]
        expanded_link = [{"slot":"object"}, {"slot":"runtime"},
            {"inventory_path":{"inventory":data["library"],"path":"lib/library"}},
            {"literal":"-o"}, {"slot":"output"}]
        if mac:
            expanded_link += [*sdk_searches, *[{"literal":v} for v in ["-arch","arm64","-platform_version","macos","27.0.0","27.0","-Z","-liconv","-lSystem"]]]
        else:
            expanded_link += [{"prefixed_directory":{"prefix":"-L","inventory":data["library"],"path":"lib","role":"library-search"}},
                              {"literal":"-m"},{"literal":"aarch64linux"},{"literal":"-nostdlib"}]
        settings = add("profile-settings", tagged("rava.profile-settings", target=target, profile=profile, native_abi=1,
            compile={"tool":"cc","arguments":compile_args}, link={"tool":"cc","arguments":link_args},
            driver_commands=[{"stage":"compile","commands":[{"executable":{"inventory":tool,"path":"bin/cc"},"arguments":expanded_compile}]},
                             {"stage":"link","commands":[{"executable":{"inventory":tool,"path":"bin/ld"},"arguments":expanded_link}]}],
            llvm={"source_filename":"rava","debug":"none"}, path_remapping=[],
            environment=[{"name":k,"value":v} for k,v in sorted(env.items())]))
        toolchain = {"release_version": VERSION, "compiler": compiler, "core_catalog": core, "runtime": artifacts["runtime"], "reference_runner": artifacts["reference"], "private_bridge": bridge, "native_sdk": None, "rust_toolchain": None, "native_tools": [{"key": "cc", "digest": tool}], "target_image": image, "profile_settings": settings}
        qualification = add("qualification", tagged("rava.toolchain-qualification", target=target, profile=profile, toolchain_digest=digest(encoded(toolchain)), compiler_artifact=artifacts["compiler"], checks=checks, maintainer="fixture-maintainer", reviewer="fixture-reviewer"))
        rows.append({"target": target, "profile": profile, "toolchain": toolchain, "qualification": qualification})
        configuration = tagged("rava.build-configuration", root_configuration="fixture", root_features=["alpha", "beta"], target=target, profile=profile, language_profile=LANGUAGE, toolchain=toolchain, expected_standard_bundle_digest=standard, engines=["native", "reference"], host_build_profile="native-host-v1")
        (ROOT / (target + "-" + profile + ".json")).write_bytes(encoded(configuration))
catalog = tagged("rava.toolchain-catalog", **common, language_profile=LANGUAGE, releases=releases, rows=rows, objects=[{"digest": d, "kind": kind, "length": len(data)} for d, (kind, data) in sorted(OBJECTS.items())])
# The catalog has no base artifact fields beyond its exact semantic header.
catalog_bytes = encoded(catalog)
(ROOT / "catalog.json").write_bytes(catalog_bytes)
(ROOT / "objects").mkdir(exist_ok=True)
for identity, (kind, data) in OBJECTS.items():
    (ROOT / "objects" / identity).write_bytes(data)
(ROOT / "index.json").write_bytes(encoded({"catalog_digest": digest(catalog_bytes), "objects": [{"digest": d, "kind": k, "length": len(b)} for d, (k, b) in sorted(OBJECTS.items())]}))
print(f"{len(OBJECTS)} objects; 4 Configuration vectors; catalog {digest(catalog_bytes)}")
