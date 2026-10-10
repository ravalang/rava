//! Canonical M03 diagnostics and original source ranges.
use rava_source::{Diagnostic, SourceLimit, SourceSnapshot, SourceStore};
fn source(text: &str) -> std::sync::Arc<SourceSnapshot> {
    SourceStore::default()
        .add("narrative.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn reject(text: &str, code: &str) -> Vec<Diagnostic> {
    let snapshot = source(text);
    let diagnostics = rava_compiler::compile(&snapshot).unwrap_err();
    assert!(
        diagnostics.iter().any(|d| d.code == code),
        "expected {code}: {diagnostics:?}"
    );
    diagnostics
}
#[test]
fn canonical_narrative_fixtures_keep_the_registered_diagnostics() {
    let cases = [
        (
            include_str!(
                "../../../docs/spec/v0.1/conformance/static-negative/counted-outcome-predicate.rava"
            ),
            "E_TYPE",
        ),
        (
            include_str!(
                "../../../docs/spec/v0.1/conformance/static-negative/percentage-over-one.rava"
            ),
            "E_RANGE",
        ),
        (
            include_str!(
                "../../../docs/spec/v0.1/conformance/static-negative/stage-after-aggregate.rava"
            ),
            "E_QUERY_TERMINAL",
        ),
        (
            include_str!(
                "../../../docs/spec/v0.1/conformance/static-negative/stale-row-after-map.rava"
            ),
            "E_SCOPE",
        ),
        (
            include_str!(
                "../../../docs/spec/v0.1/conformance/static-negative/first-one-is-still-list.rava"
            ),
            "E_TYPE",
        ),
        (
            include_str!(
                "../../../docs/spec/v0.1/conformance/static-negative/unbound-narrative-vocabulary.rava"
            ),
            "E_VOCABULARY",
        ),
    ];
    for (text, code) in cases {
        reject(text, code);
    }
}
#[test]
fn percentage_limits_use_exact_decimal_values() {
    for spelling in ["0", "100", "99.9999999999999999999999999999"] {
        let text = format!(
            "def main() ret Bool =\n  return at least {spelling}% of [true] as flag satisfy flag\n"
        );
        assert!(rava_compiler::compile(&source(&text)).is_ok(), "{spelling}");
    }
    for spelling in [
        "101",
        "100.0000000000000000000000000001",
        "99999999999999999999999999999",
    ] {
        let text = format!(
            "def main() ret Bool =\n  return at least {spelling}% of [true] as flag satisfy flag\n"
        );
        reject(&text, "E_RANGE");
    }
}
#[test]
fn query_and_rule_effects_are_checked_before_execution() {
    let effectful = "def observe(value of Int) ret Bool requires [Console] =\n  return value > 0\n";
    for body in [
        "rule positive for Int =\n  call observe(value: it)\n",
        "def main() ret Bool =\n  return all [1] as item satisfy call observe(value: item)\n",
        "def main() ret List of Int =\n  return from [1] as item\n    keep those where call observe(value: item)\n",
    ] {
        reject(&format!("{effectful}{body}"), "E_EFFECT");
    }
}
#[test]
fn narrative_diagnostics_preserve_original_line_ending_ranges() {
    let template = "# café 😀\ndef main() ret List of Int =\n  return from [1] as old\n    then transform each to old + 1 as fresh\n    then transform each to old as result\n";
    for newline in ["\n", "\r\n", "\r"] {
        let text = template.replace('\n', newline);
        let diagnostics = reject(&text, "E_SCOPE");
        let offset = text.rfind("old as result").unwrap();
        let range = diagnostics
            .iter()
            .find(|d| d.code == "E_SCOPE")
            .unwrap()
            .labels[0]
            .span
            .range();
        assert_eq!(range, offset..offset + 3);
    }
}
