#!/usr/bin/env python3
"""Independently derive P03 golden bytes from the retained TOML/source fixtures."""

import argparse
import hashlib
import json
from pathlib import Path
import tomllib


ROOT = Path(__file__).resolve().parent
CONTEXT = {
    "language_profile": "0.1/M06-04-tasks",
    "standard_bundle_digest": None,
}


def canonical(value):
    return (json.dumps(value, sort_keys=True, ensure_ascii=True, separators=(",", ":")) + "\n").encode("ascii")


def digest(value):
    return hashlib.sha256(value).hexdigest()


def envelope(schema, value):
    return canonical({"schema": schema, "version": 1, "value": value})


def derive(name, children):
    original_manifest = (ROOT / f"{name}-rava.toml").read_bytes()
    source = (ROOT / f"{name}-source.rava").read_bytes()
    authored = tomllib.loads(original_manifest.decode("utf-8"))
    assert set(authored.get("dependencies", {})) == set(children)
    assert all(set(item) == {"path"} for item in authored.get("dependencies", {}).values())
    assert "native" not in authored and "build" not in authored
    assert len(authored["modules"]) == 1
    modules = [{"domain": domain, "path": path} for domain, path in sorted(authored["modules"].items())]
    files = [{"path": modules[0]["path"], "length": len(source), "digest": digest(source)}]
    dependencies = [{"alias": alias, "instance": instance} for alias, instance in sorted(children.items())]
    package = authored.get("package")
    normalized = {
        "project": {key: authored["project"][key] for key in ("language", "unicode", "markdown")},
        "package": None if package is None else {
            "name": package["name"], "version": package["version"], "exports": sorted(package["exports"])
        },
        "modules": modules,
        "standard": sorted(authored.get("standard", {}).get("modules", [])),
        "native": None,
        "build": None,
        "dependencies": [dict(item, kind="local") for item in dependencies],
    }
    assert set(normalized) == {"project", "package", "modules", "standard", "native", "build", "dependencies"}
    assert normalized["native"] is None and normalized["build"] is None
    assert normalized["standard"] == []
    manifest = envelope("rava.local-manifest", normalized)
    content = envelope("rava.local-content", {"manifest": normalized, "files": files})
    instance = envelope("rava.package-instance", {
        "kind": "local",
        "local_content_digest": digest(content),
        "semantic_context": CONTEXT,
        "dependencies": dependencies,
    })
    original = envelope("rava.local-input", {
        "manifest": {"length": len(original_manifest), "digest": digest(original_manifest)},
        "files": files,
    })
    return {
        f"{name}-rava.toml": original_manifest,
        f"{name}-source.rava": source,
        f"{name}-manifest.json": manifest,
        f"{name}-content.json": content,
        f"{name}-instance.json": instance,
        f"{name}-input.json": original,
    }


def expected():
    files = derive("leaf", {})
    child = digest(files["leaf-instance.json"])
    files.update(derive("parent", {"Library": child}))
    files.update(derive("parent-relocated", {"Library": child}))
    equal = [[f"parent-{kind}.json", f"parent-relocated-{kind}.json"] for kind in ("manifest", "content", "instance")]
    different = [["parent-input.json", "parent-relocated-input.json"]]
    assert all(files[left] == files[right] for left, right in equal)
    assert all(files[left] != files[right] for left, right in different)
    assert len(files) == 18
    files["INDEX.json"] = canonical({
        "schema": "rava.p03-fixtures",
        "version": 1,
        "context": CONTEXT,
        "files": [{"path": path, "length": len(data), "sha256": digest(data)} for path, data in sorted(files.items())],
        "relations": {"equal_canonical_files": equal, "different_canonical_files": different},
    })
    return files


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="regenerate canonical JSON files and INDEX.json")
    args = parser.parse_args()
    files = expected()
    if args.write:
        for path, data in files.items():
            if path.endswith(".json"):
                (ROOT / path).write_bytes(data)
    mismatches = [path for path, data in files.items() if (ROOT / path).read_bytes() != data]
    if mismatches:
        raise SystemExit("Fixture byte mismatches: " + ", ".join(mismatches))
    print("18 fixtures and index verified; required null fields and relocation relations passed")
    print("leaf instance:", digest(files["leaf-instance.json"]))
    print("parent instance:", digest(files["parent-instance.json"]))


if __name__ == "__main__":
    main()
