//! Isolated tools compile retained bytes and select entries without changing source meaning.
#![cfg(unix)]
use rava_compiler::{package::Package, standard::StandardContext};
use rava_source::{SourceLimit, SourceStore};
use std::{path::PathBuf, sync::Arc};
fn source(name: &str, text: &str) -> Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn package(text: &str) -> Package {
    Package::standalone_with_context(
        source("/captured/source.rava", text),
        &StandardContext::from_root(PathBuf::from("/absent-standard")),
    )
    .unwrap()
}
#[test]
fn selected_standalone_test_keeps_ordinary_main_and_calls() {
    let p = package(
        "def main() ret Int =\n  return 42\ndef passes() ret Bool =\n  return call main() is 42\n",
    );
    let program = p.compile(Some("passes")).unwrap();
    assert_eq!(
        program.selected_test_entry().unwrap().assertion,
        rava_core::entry::Assertion::Bool
    );
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "true\n"
    );
    assert_eq!(
        rava_reference::execute(&p.compile(None).unwrap(), Default::default())
            .unwrap()
            .output,
        "42\n"
    );
}
#[test]
fn restored_capture_needs_no_source_paths_and_rejects_tampering() {
    let p = package("domain Sample\ndef main() ret Bool =\n  return true\n");
    let capture = p.capture();
    let restored = capture.restore().unwrap();
    assert_eq!(restored.root, p.root);
    assert_eq!(restored.sources()[0].text(), p.sources()[0].text());
    assert_eq!(
        rava_reference::execute(&restored.compile(Some("main")).unwrap(), Default::default())
            .unwrap()
            .output,
        "true\n"
    );
    let mut damaged = capture.clone();
    damaged.modules[0].source.text.push(' ');
    assert!(damaged.restore().is_err());
    let mut damaged = capture.clone();
    damaged.compiler_digest = "0".repeat(64);
    assert!(damaged.restore().is_err());
    let mut damaged = capture;
    damaged.modules[0].domain = "Other".into();
    assert!(damaged.restore().is_err());
}
#[test]
fn standalone_example_is_a_separate_public_consumer() {
    let p = package("def main() ret Int =\n  return 7\n");
    let example = p
        .with_example(source(
            "<example>",
            "domain Example\ndef main() ret Bool =\n  return true\n",
        ))
        .unwrap();
    assert_eq!(
        rava_reference::execute(
            &example.compile(Some("Example.main")).unwrap(),
            Default::default()
        )
        .unwrap()
        .output,
        "true\n"
    );
    assert_eq!(
        rava_reference::execute(&p.compile(None).unwrap(), Default::default())
            .unwrap()
            .output,
        "7\n"
    );
    assert!(
        p.with_example(source(
            "<invalid>",
            "domain Example\nimport App as A\ndef main() ret Bool =\n  return true\n"
        ))
        .is_err()
    );
}

#[test]
fn example_admission_precedes_parsing_and_retains_valid_diagnostic_facts() {
    let p = package("def main() ret Int =\n  return 7\n");
    let text = "?".repeat(65_537);
    let errors = p.with_example(source("<too large>", &text)).unwrap_err();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].code, "E_METADATA");
    assert!(errors[0].message.contains("limit"));
    errors[0].explanation.as_ref().unwrap().validate().unwrap();
}

#[test]
fn selected_entry_and_global_initialization_keep_distinct_source_origins() {
    let p = package(
        "let offset be 40\ndef main() ret Int =\n  return offset\ndef passes() ret Bool =\n  return call main() plus 2 is 42\n",
    );
    let program = p.compile(Some("passes")).unwrap();
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "true\n"
    );
    let concepts = program.concepts().unwrap();
    let origins: std::collections::BTreeSet<_> = (0..program.functions().len())
        .filter_map(
            |i| match concepts.origin(rava_core::FunctionId(i)).unwrap() {
                rava_core::concepts::FunctionOrigin::Source(source) => Some((
                    source.declaration.clone(),
                    source.type_arguments.clone(),
                    source.derivation,
                )),
                _ => None,
            },
        )
        .collect();
    let source_count = (0..program.functions().len())
        .filter(|i| {
            matches!(
                concepts.origin(rava_core::FunctionId(*i)).unwrap(),
                rava_core::concepts::FunctionOrigin::Source(_)
            )
        })
        .count();
    assert_eq!(origins.len(), source_count);
    assert_eq!(concepts.ownership().source_count(), program.sources().len());
}

#[test]
fn legacy_capture_preserves_wire_order_and_canonical_standalone_owners() {
    use rava_source::identity::ModuleIdentity;
    let root = std::env::temp_dir().join(format!(
        "rava-captured-standard-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    rava_stdlib::write_payload(&root).unwrap();
    let p = Package::standalone_with_context(
        source(
            "/captured/zulu.rava",
            "domain Zulu\nimport Rava.String as Strings\ndef main() ret Nat =\n  return call Strings.grapheme count(of: \"hi\")\n",
        ),
        &StandardContext::from_root(root.clone()),
    )
    .unwrap();
    std::fs::remove_dir_all(root).unwrap();
    let capture = p.capture();
    let domains: Vec<_> = capture.modules.iter().map(|m| m.domain.as_str()).collect();
    let mut ordered = domains.clone();
    ordered.sort_unstable();
    assert_eq!(domains, ordered);
    assert_eq!(domains.last(), Some(&"Zulu"));
    let bytes = serde_json::to_vec(&capture).unwrap();
    let restored = capture.restore().unwrap();
    assert_eq!(serde_json::to_vec(&restored.capture()).unwrap(), bytes);
    assert_eq!(
        restored.modules.keys().collect::<Vec<_>>(),
        p.modules.keys().collect::<Vec<_>>()
    );
    assert!(restored.modules.contains_key(&ModuleIdentity::Standalone {
        domain: Some("Zulu".into())
    }));
    assert_eq!(restored.project_modules().count(), 1);
    for unit in restored.modules.values() {
        assert_eq!(unit.is_project(), unit.domain == "Zulu");
    }
    let example = restored
        .with_example(source(
            "<example>",
            "domain Example\ndef main() ret Bool =\n  return true\n",
        ))
        .unwrap();
    assert!(example.modules.contains_key(&ModuleIdentity::Standalone {
        domain: Some("Example".into())
    }));
    assert!(!example.modules.contains_key(&ModuleIdentity::Standalone {
        domain: Some("Zulu".into())
    }));
    assert_eq!(example.project_modules().count(), 1);
}

#[test]
fn unnamed_standalone_capture_retains_its_null_domain_identity() {
    let p = package("def main() ret Int =\n  return 1\n");
    let restored = p.capture().restore().unwrap();
    assert!(
        restored
            .modules
            .contains_key(&rava_source::identity::ModuleIdentity::Standalone { domain: None })
    );
    assert_eq!(restored.order, p.order);
}
