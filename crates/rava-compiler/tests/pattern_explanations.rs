use rava_source::{
    Diagnostic, SourceLimit, SourceSnapshot, SourceStore,
    diagnostic::{FactValue, Reason},
};
use std::sync::Arc;

fn reject(text: &str, reason: Reason) -> (Arc<SourceSnapshot>, Diagnostic) {
    let source = SourceStore::default()
        .add("pattern.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let ds = rava_compiler::compile(&source).unwrap_err();
    assert!(
        ds.iter()
            .all(|d| d.explanation.as_ref().is_some_and(|e| e.validate().is_ok())),
        "{ds:?}"
    );
    let d = ds
        .iter()
        .find(|d| d.explanation.as_ref().unwrap().reason == reason)
        .unwrap_or_else(|| panic!("{reason:?}: {ds:?}"))
        .clone();
    (source, d)
}

#[test]
fn pattern_payloads_explain_both_binding_directions() {
    for (pattern, expected, actual) in [("Value", 1, 0), ("Missing with item", 0, 1)] {
        let text = format!(
            "type Choice is either\n  Value with Int\n  or Missing\ndef inspect(value of Choice) ret Int =\n  return when value\n    is {pattern} then\n      yield 42\n    otherwise\n      yield 0\n"
        );
        let (s, d) = reject(&text, Reason::PayloadArity);
        assert!(s.slice(d.labels[0].span).unwrap().contains(pattern));
        let e = d.explanation.as_ref().unwrap();
        assert!(e.facts.iter().any(|f| matches!(f.value, FactValue::Arity { expected: a, actual: b, .. } if a == expected && b == actual)));
        assert!(d.notes[0].contains(if expected == 1 {
            "with ⟨local name⟩"
        } else {
            "is Missing then"
        }));
        if expected == 1 {
            assert!(d.message.contains("Int"));
        }
    }
}

#[test]
fn pattern_fields_retain_owner_candidates_and_both_duplicate_origins() {
    let template = |pattern: &str| {
        format!(
            "type Item has\n  value of Int\ndef read(item of Item) ret Int =\n  return when item\n    has fields ({pattern}) then\n      yield 1\n"
        )
    };
    let (s, d) = reject(&template("vaule as n"), Reason::UnknownField);
    assert_eq!(s.slice(d.labels[0].span).unwrap(), "vaule");
    assert!(
        d.explanation
            .as_ref()
            .unwrap()
            .proposals
            .iter()
            .any(|p| p.edits.iter().any(|e| e.replacement == "value"))
    );
    let (s, d) = reject(
        &template("value as n, value as other"),
        Reason::DuplicateField,
    );
    assert_eq!(d.rule, Some("R023"));
    assert_eq!(s.slice(d.labels[0].span).unwrap(), "value");
    assert_eq!(s.slice(d.labels[1].span).unwrap(), "value");
    assert_ne!(d.labels[0].span, d.labels[1].span);
}

#[test]
fn standalone_import_explains_the_missing_package_context() {
    let (s, d) = reject(
        "domain App\nimport Library as Lib\ndef main() ret Int =\n  return 0\n",
        Reason::ImportContext,
    );
    assert_eq!(d.code, "E_IMPORT");
    assert_eq!(s.slice(d.labels[0].span).unwrap(), "Library");
    assert!(d.notes[0].contains("--manifest"));
}

#[test]
fn bundled_import_without_dots_has_complete_machine_evidence() {
    for (module, _) in rava_core::standard::MODULE_ALIASES {
        let compact = module.replace('.', "");
        let (source, diagnostic) = reject(
            &format!("import {compact} as Library\ndef main() ret Bool =\n  return true\n"),
            Reason::ImportContext,
        );
        assert!(diagnostic.message.contains(module), "{diagnostic:?}");
        assert_eq!(source.slice(diagnostic.labels[0].span).unwrap(), compact);
        let json = rava_diagnostics::machine::diagnostic_json(
            &rava_diagnostics::Sources::new([source.as_ref()]),
            &diagnostic,
        );
        assert_eq!(json["explanation"]["reason"], "packages.import_context");
        assert!(diagnostic.notes[0].contains(&format!("import {module} as")));
    }
}
