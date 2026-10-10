"""Check implementation coverage identities and registered source fixtures."""
from pathlib import Path
import json
import re

ROOT = Path(__file__).resolve().parent.parent
spec = ROOT / "docs/spec/v0.1"
registry = json.loads((ROOT / "tools/coverage.json").read_text())
ids = re.findall(r"\*\*(R\d{3}) —", (spec / "SPECIFICATION.md").read_text())
assert ids == [f"R{i:03}" for i in range(1, 77)]
assert [row["rule"] for row in registry["rules"]] == ids
stages = {"syntax", "static", "runtime", "diagnostics", "integration", "backend"}
for row in registry["rules"]:
    assert set(row["stages"]) == stages, row["rule"]
    assert set(row["stages"].values()) <= {"planned", "partial", "covered", "not-applicable"}
    for test in row["tests"]:
        assert (ROOT / test.split("::")[0]).is_file(), test
fixtures = json.loads((spec / "conformance/static-expectations.json").read_text())
assert len({f["path"] for f in fixtures}) == len(fixtures)
for fixture in fixtures:
    assert fixture["rule"] in ids
    assert (spec / fixture["path"]).is_file()
print(f"Coverage registry: {len(ids)} rules and {len(fixtures)} semantic fixtures")
