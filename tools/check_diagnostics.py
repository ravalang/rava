"""Check the reviewed diagnostic catalog against production identities and contracts.

This source inventory is a change detector. The catalog's executable fixtures
establish behavior; lexical references alone never establish test coverage.
"""
from pathlib import Path
import hashlib
import json
import re

ROOT = Path(__file__).resolve().parent.parent
CATALOG = ROOT / "tools/diagnostics/catalog.json"


def rust_mask(text):
    """Keep code offsets while masking comments, string contents and characters."""
    pattern = r'//[^\n]*|/\*|r(\#*)"|"|\'(?:\\.|[^\'\\\n])\''
    out = list(text)
    offset = 0
    while True:
        match = re.search(pattern, text[offset:])
        if not match:
            break
        start = offset + match.start()
        token = match.group()
        end = offset + match.end()
        if token == "/*":
            depth = 1
            while depth and end < len(text):
                nested = re.search(r"/\*|\*/", text[end:])
                if not nested:
                    end = len(text)
                    break
                end += nested.end()
                depth += 1 if nested.group() == "/*" else -1
        elif token.startswith("r"):
            delimiter = '"' + (match.group(1) or "")
            close = text.find(delimiter, end)
            end = len(text) if close < 0 else close + len(delimiter)
        elif token == '"':
            close = re.search(r'(?:\\.|[^"\\])*"', text[end:])
            end = len(text) if close is None else end + close.end()
        for i in range(start, end):
            if out[i] != "\n":
                out[i] = " "
        offset = end
    return "".join(out)


def close_brace(mask, opening):
    depth = 1
    for i in range(opening + 1, len(mask)):
        if mask[i] == "{":
            depth += 1
        elif mask[i] == "}":
            depth -= 1
            if depth == 0:
                return i + 1
    raise ValueError("Unclosed Rust item")


def test_regions(text, mask):
    regions = []
    for match in re.finditer(r"#\[cfg\(test\)\]|#\[test\]", mask):
        opening = mask.find("{", match.end())
        if opening >= 0 and ";" not in mask[match.end():opening]:
            regions.append((match.start(), close_brace(mask, opening)))
    return regions


def functions(text, mask):
    result = []
    for match in re.finditer(r"\bfn\s+(\w+)\s*(?:<[^{};]*>)?\s*\(", mask):
        opening = mask.find("{", match.end())
        if opening < 0:
            continue
        # Trait declarations have no body.
        if ";" in mask[match.end():opening]:
            continue
        result.append((match.start(), close_brace(mask, opening), match.group(1)))
    return result


def reasons(root=ROOT):
    text = (root / "crates/rava-source/src/diagnostic.rs").read_text()
    return {variant: {"id": identity, "family": family,
                      "required_evidence": re.findall(r"\w+", evidence)}
            for variant, identity, family, evidence in re.findall(
                r'^    (\w+) => \("([^"]+)", (\w+), \[([^\]]*)\]\)', text, re.M)}


def inventory(root=ROOT):
    definitions = reasons(root)
    producers = {reason: set() for reason in definitions}
    fixtures = {reason: set() for reason in definitions}
    builders = []
    for path in sorted((root / "crates").rglob("*.rs")):
        relative = path.relative_to(root).as_posix()
        text = path.read_text()
        mask = rust_mask(text)
        tests = test_regions(text, mask)
        funcs = functions(text, mask)

        def is_test(at):
            return (path.name == "tests.rs" or path.name.endswith("_tests.rs")
                    or "tests" in path.relative_to(root).parts
                    or any(a <= at < b for a, b in tests))

        def function(at):
            enclosing = [(b-a, name) for a, b, name in funcs if a <= at < b]
            return min(enclosing)[1] if enclosing else "module"

        for match in re.finditer(r"\bReason::(\w+)", mask):
            if match.group(1) in definitions:
                target = fixtures if is_test(match.start()) else producers
                target[match.group(1)].add(relative + "::" + function(match.start()))
        for reason, definition in definitions.items():
            for match in re.finditer(re.escape('"' + definition["id"] + '"'), text):
                if is_test(match.start()):
                    fixtures[reason].add(relative + "::" + function(match.start()))
        # Every low-level constructor has a reviewed owner. A new call site,
        # changed builder body or newly bypassing path requires catalog review.
        for start, end, name in funcs:
            if is_test(start):
                continue
            body = mask[start:end]
            calls = len(re.findall(r"\bDiagnostic::(?:error|at)\s*\(|(?<!\w)issue\s*\(", body))
            if name == "issue":
                calls -= 1  # declaration, not a call
            if calls:
                builders.append({"producer": relative + "::" + name, "constructors": calls,
                                 "sha256": hashlib.sha256(text[start:end].encode()).hexdigest()})
    return {"producers": {r: sorted(v) for r, v in producers.items()},
            "fixtures": {r: sorted(v) for r, v in fixtures.items()}, "builders": builders}


def situations(root=ROOT):
    """Preserve normative identities and exact schemas, including non-error payloads."""
    library = (root / "docs/spec/v0.1/LIBRARY.md").read_text()
    shapes = (root / "crates/rava-core/src/resources.rs").read_text()
    rows = []
    for match in re.finditer(r"^    Shape \{\n(.*?)^    \},", shapes, re.M | re.S):
        body = match.group(1)
        rows.append({"name": re.search(r'name: "([^"]+)"', body).group(1),
                     "kind": re.search(r'kind: "([^"]+)"', body).group(1),
                     "fields": re.findall(r'\("([^"]+)", "([^"]*)"\)', body)})
    enums = []
    for path in sorted((root / "crates").glob("*/src/**/*.rs")):
        text = path.read_text()
        mask = rust_mask(text)
        for match in re.finditer(r"\bpub enum (\w*(?:Error|Issue|Failure)\w*)[^{}]*\{", mask):
            end = close_brace(mask, match.end() - 1)
            body = text[match.start():end]
            enums.append({"name": match.group(1), "source": path.relative_to(root).as_posix(),
                          "variants": re.findall(r"^    ([A-Z]\w*)\s*(?:[,({])", body, re.M),
                          "sha256": hashlib.sha256(body.encode()).hexdigest()})
    contract_paths = {
        "crates/rava-compiler/src/elaboration/types.rs",
        "crates/rava-compiler/src/elaboration/narrative.rs",
        "crates/rava-compiler/src/elaboration/resources.rs",
    }
    return {"normative": sorted(set(re.findall(r"\b[A-Z]\w*(?:Issue|Violation|Concern)\b", library))),
            "resource_shapes": rows,
            "public_conditions": enums,
            "source_contracts": {str(p.relative_to(root)): hashlib.sha256(p.read_bytes()).hexdigest()
                                 for p in sorted((root / "crates").rglob("*.rs"))
                                 if (p.name in ("contracts.rs", "prelude.rs", "tree.rs")
                                     or p.relative_to(root).as_posix() in contract_paths)
                                 and "src" in p.parts}}


def fixture_exists(root, fixture):
    path, _, name = fixture.partition("::")
    file = root / path
    if not file.is_file():
        return False
    if not name:
        return True
    return bool(re.search(r"\b(?:fn|def)\s+" + re.escape(name) + r"\s*\(", file.read_text()))


def check(root=ROOT, catalog=None):
    if catalog is None:
        catalog = json.loads((root / CATALOG.relative_to(ROOT)).read_text())
    definitions = reasons(root)
    live = inventory(root)
    assert catalog["schema_version"] == 1
    assert catalog["unresolved"] == [], catalog["unresolved"]
    assert set(catalog["reasons"]) == set(definitions), "Reason registration changed"
    assert catalog["builders"] == live["builders"], "Diagnostic builder changed: review its catalog route and tests"
    for reason, definition in definitions.items():
        row = catalog["reasons"][reason]
        for key, value in definition.items():
            assert row[key] == value, (reason, key)
        assert row["producers"] == live["producers"][reason] and row["producers"], (reason, "producers")
        for key in ("fixtures", "source_domains", "proposal_policy", "adapters", "codes", "contracts"):
            assert row[key], (reason, key)
        assert all(fixture_exists(root, f) for f in row["fixtures"]), (reason, "fixture")
    registry = json.loads((root / "tools/coverage.json").read_text())
    assert [r["rule"] for r in catalog["rules"]] == [r["rule"] for r in registry["rules"]]
    for rule in catalog["rules"]:
        assert rule["role"] and rule["fixtures"] and rule["contract"]
        assert all(r in definitions for r in rule["reasons"])
        assert all(fixture_exists(root, f) for f in rule["fixtures"])
    assert [p["signature"] for p in catalog["primitives"]] == registry["primitives"], "Primitive contract changed"
    for primitive in catalog["primitives"]:
        assert primitive["signature_failure"] and primitive["effect_authority"] and primitive["situation_policy"]
        assert all(fixture_exists(root, f) for f in primitive["fixtures"])
    assert catalog["situations"]["inventory"] == json.loads(json.dumps(situations(root))), "Situation schema changed"
    assert all(fixture_exists(root, f) for f in catalog["situations"]["fixtures"])
    assert len({r["family"] for r in definitions.values()}) == 25
    original = json.loads((root / "tools/diagnostics/inventory.json").read_text())
    codes = {code for row in catalog["reasons"].values() for code in row["codes"]}
    assert set(original["code_occurrences"]) <= codes, "Historical diagnostic code omitted"
    return {"reasons": len(definitions), "families": 25, "rules": len(catalog["rules"]),
            "primitives": len(catalog["primitives"]), "builders": len(live["builders"]), "unresolved": 0}


if __name__ == "__main__":
    print("Diagnostic catalog: " + json.dumps(check(), sort_keys=True))
