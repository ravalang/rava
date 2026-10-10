//! Whole-registry checks complement the contextual, per-family acceptance cases.
use rava_source::{
    Diagnostic, SourceLimit, SourceSnapshot, SourceStore,
    diagnostic::{FactValue, Reason},
};
use std::{path::Path, sync::Arc};

fn source(text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add("catalog.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn evidence(d: &Diagnostic) {
    d.explanation
        .as_ref()
        .expect("production diagnostic needs a registered reason")
        .validate()
        .unwrap();
    static CATALOG: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    let catalog = CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("../../../tools/diagnostics/catalog.json")).unwrap()
    });
    let name = format!("{:?}", d.explanation.as_ref().unwrap().reason);
    assert!(
        catalog["reasons"][&name]["codes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == d.code),
        "catalog code for {name}: {d:?}"
    );
}

#[test]
fn constructor_carrier_and_guard_errors_keep_their_semantic_reason() {
    for (text, reason) in [
        (
            "type Choice is either\n  One\ndef main() ret Choice =\n  return Unknown\n",
            Reason::UnknownConstructor,
        ),
        (
            "type Choice is either\n  One\ndef main() ret Choice =\n  return Choice {}\n",
            Reason::RecordRequired,
        ),
        (
            "def inspect(value of Json) ret Int =\n  return when value\n    has fields (value as item) then\n      yield 0\n",
            Reason::PrivateCarrier,
        ),
        (
            "def inspect(value of Int) ret Outcome of Bool because ArithmeticIssue =\n  return perfect with (all [1] as item satisfy (item divided by 2)? > 0.0)\n",
            Reason::GuardTransfer,
        ),
    ] {
        let ds = rava_compiler::compile(&source(text)).unwrap_err();
        for d in &ds {
            evidence(d);
        }
        assert!(
            ds.iter()
                .any(|d| d.explanation.as_ref().unwrap().reason == reason),
            "{reason:?}: {ds:?}"
        );
    }
}

#[test]
fn every_primitive_reports_its_actual_labelled_signature() {
    for primitive in rava_compiler::catalog::PRIMITIVES {
        let text = format!(
            "def main() ret Unit requires [{}] =\n  let result be call {}(unexpected: true)\n  return ()\n",
            rava_core::LanguageProfile::V0_1.effect_names().join(", "),
            primitive.name
        );
        let ds = rava_compiler::compile(&source(&text)).unwrap_err();
        for d in &ds {
            evidence(d);
        }
        let d = ds
            .iter()
            .find(|d| d.explanation.as_ref().unwrap().reason == Reason::UnknownArgument)
            .unwrap_or_else(|| panic!("{}: {ds:?}", primitive.name));
        assert!(d.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(&f.value,
            FactValue::Signature { parameters, .. } if parameters.iter().map(|(n,_)| n.as_str()).collect::<Vec<_>>() == primitive.parameters.iter().map(|(n,_)| *n).collect::<Vec<_>>())), "{}: {d:?}", primitive.name);
    }
}

#[test]
fn every_effectful_primitive_preserves_its_required_effects() {
    for primitive in rava_compiler::catalog::PRIMITIVES
        .iter()
        .filter(|p| !p.effects.is_empty())
    {
        let text = format!(
            "def main() ret Unit =\n  let result be call {}(unexpected: true)\n  return ()\n",
            primitive.name
        );
        let ds = rava_compiler::compile(&source(&text)).unwrap_err();
        for d in &ds {
            evidence(d);
        }
        let d = ds
            .iter()
            .find(|d| d.explanation.as_ref().unwrap().reason == Reason::RequiredEffects)
            .unwrap_or_else(|| panic!("{}: {ds:?}", primitive.name));
        assert!(d.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(&f.value,
            FactValue::Effects { required, .. } if primitive.effects.iter().all(|effect| required.iter().any(|v| v == effect)))), "{d:?}");
    }
}

#[test]
fn registered_situation_variants_keep_their_real_cases_and_payloads() {
    for shape in rava_core::resources::SHAPES
        .iter()
        .filter(|s| s.kind == "variant" && s.name.ends_with("Issue"))
    {
        let name = if shape.generics.is_empty() {
            shape.name.into()
        } else {
            format!(
                "{} of ({})",
                shape.name,
                shape
                    .generics
                    .iter()
                    .map(|_| "Int")
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let text = format!(
            "def inspect(value of {name}) ret Int =\n  return when value\n    is anything where false then\n      yield 0\n"
        );
        let ds = rava_compiler::compile(&source(&text)).unwrap_err();
        for d in &ds {
            evidence(d);
        }
        let d = ds
            .iter()
            .find(|d| d.explanation.as_ref().unwrap().reason == Reason::MissingCases)
            .unwrap_or_else(|| panic!("{}: {ds:?}", shape.name));
        let e = d.explanation.as_ref().unwrap();
        assert!(e.facts.iter().any(|f| matches!(&f.value, FactValue::Cases { missing, .. } if shape.fields.iter().all(|(name, _)| missing.iter().any(|case| case.contains(name))))), "{}: {d:?}", shape.name);
    }
}

#[test]
fn every_normative_negative_fixture_has_valid_structured_evidence() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/spec/v0.1");
    let fixtures: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("conformance/static-expectations.json")).unwrap(),
    )
    .unwrap();
    for fixture in fixtures.as_array().unwrap() {
        let text = std::fs::read_to_string(root.join(fixture["path"].as_str().unwrap())).unwrap();
        let snapshot = source(&text);
        let ds = rava_compiler::compile(&snapshot).unwrap_err();
        assert!(
            ds.iter()
                .any(|d| Some(d.code) == fixture["expected_diagnostic"].as_str()),
            "{fixture}: {ds:?}"
        );
        for d in &ds {
            evidence(d);
            let json = rava_diagnostics::diagnostic_json(
                &rava_diagnostics::Sources::new([snapshot.as_ref()]),
                d,
            );
            assert!(json["explanation"]["reason"].is_string(), "{json}");
            assert!(!json.to_string().contains("\\u001b"));
        }
    }
}
