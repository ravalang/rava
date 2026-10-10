use super::*;
use crate::configuration_fixture;
use rava_source::{SourceStore, identity::IdentityWireContext};
fn source(name: &str, text: &str) -> Arc<SourceSnapshot> {
    sized(name, text, 100_000)
}
fn sized(name: &str, text: &str, max_bytes: usize) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit { max_bytes })
        .unwrap()
}
fn package(program: &str, standard: bool) -> Package {
    let original = source("/absent/base.rava", program);
    let domain = ast::parse(&original).unwrap().domain;
    Package::from_immutable_standalone(
        original,
        domain.as_deref(),
        if standard {
            standards("Rava.String")
        } else {
            vec![]
        },
        Arc::new(configuration_fixture::configuration(crate::package::hash)),
        0,
    )
    .unwrap()
}
fn example_source(body: &str) -> Arc<SourceSnapshot> {
    source("/absent/documentation.rava", body)
}
#[test]
fn canonical_standalone_entry_keeps_authored_main_and_original_type_owners() {
    for domain in [None, Some("Model")] {
        let mut source = domain.map_or_else(String::new, |domain| format!("domain {domain}\n"));
        source.push_str("type Answer has\n  value of Int\ndef main() ret Answer =\n  return Answer {value: 42}\ndef passes() ret Bool =\n  let answer be call main()\n  return answer.value is 42\n");
        let base = package(&source, false);
        let owner = ModuleIdentity::Standalone {
            domain: domain.map(str::to_owned),
        };
        let key = SymbolKey {
            module: owner.clone(),
            kind: SymbolKind::Function,
            name: vec!["passes".into()],
        };
        let program = base.compile_entry_with_retained(&key, 2048).unwrap();
        assert_eq!(
            rava_reference::execute(&program, Default::default())
                .unwrap()
                .output,
            "true\n"
        );
        let ownership = program.concepts().unwrap().ownership();
        for (kind, name) in [
            (SymbolKind::Function, "main"),
            (SymbolKind::Function, "passes"),
            (SymbolKind::Record, "Answer"),
        ] {
            let original = SymbolKey {
                module: owner.clone(),
                kind,
                name: vec![name.into()],
            };
            let declaration = ownership.declaration(&original).unwrap();
            assert_eq!(
                declaration.declaration_span().file(),
                base.manifest_source.file()
            );
            let mut legacy = original;
            legacy.module = ModuleIdentity::Project {
                domain: domain.unwrap_or("$standalone").into(),
            };
            assert!(ownership.declaration(&legacy).is_none());
        }
        let mut missing = key.clone();
        missing.name[0] = "missing".into();
        assert_eq!(base.compile_entry(&missing).unwrap_err()[0].code, "E_ENTRY");
        let mut foreign = key;
        foreign.module = ModuleIdentity::Standalone {
            domain: Some("Other".into()),
        };
        assert_eq!(base.compile_entry(&foreign).unwrap_err()[0].code, "E_ENTRY");
    }
}
const BASE: &str =
    "domain Model\npublic def answer() ret Int =\n  return 42\ndef main() ret Int =\n  return 0\n";
const EXAMPLE: &str = "domain Documentation\nimport Model as Model\ndef main() ret Bool =\n  return call Model.answer() is 42\n";
fn standards(domain: &str) -> Vec<local::CapturedStandardInput> {
    let catalog: serde_json::Value = serde_json::from_slice(rava_stdlib::CATALOG_BYTES).unwrap();
    let rows = catalog["modules"].as_array().unwrap();
    let mut selected = std::collections::BTreeSet::new();
    let mut pending = vec![domain.to_owned()];
    while let Some(domain) = pending.pop() {
        if !selected.insert(domain.clone()) {
            continue;
        }
        let row = rows.iter().find(|r| r["domain"] == domain).unwrap();
        pending.extend(
            row["dependencies"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned()),
        );
    }
    rows.iter()
        .filter(|r| selected.contains(r["domain"].as_str().unwrap()))
        .map(|r| {
            let path = r["path"].as_str().unwrap();
            let bytes = rava_stdlib::PAYLOAD_FILES
                .iter()
                .find(|f| f.path == path)
                .unwrap()
                .bytes;
            local::CapturedStandardInput {
                domain: r["domain"].as_str().unwrap().into(),
                path: path.into(),
                // Bundled sources keep the standard source limit.
                source: sized(
                    &format!("/captured-standard/{path}"),
                    std::str::from_utf8(bytes).unwrap(),
                    crate::standard::MAX_SOURCE_BYTES,
                ),
            }
        })
        .collect()
}

#[test]
fn standalone_consumer_keeps_null_graph_original_owners_and_evidence() {
    let base = package(BASE, false);
    let binding = base
        .checked_analysis_binding_with_retained(3, 2048)
        .unwrap();
    let prepared = base
        .prepare_example_with_retained(example_source(EXAMPLE), binding.metadata_bytes() + 2048)
        .unwrap();
    let checked = prepared
        .check_with_retained(binding.metadata_bytes() + 2048)
        .unwrap();
    assert!(checked.test().is_ok());
    let context = prepared
        .evidence_context_with_retained(&binding, &checked, 2048)
        .unwrap();
    let program = prepared
        .compile_with_evidence_retained(&binding, &checked, 2048)
        .unwrap();
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "true\n"
    );
    assert!(base.resolved_sources().is_none());
    assert!(context.graph.is_none());
    assert!(
        matches!(context.generated_owner(), ModuleIdentity::Standalone { domain: Some(domain) } if domain == "Documentation")
    );
    let key = SymbolKey {
        module: ModuleIdentity::Standalone {
            domain: Some("Model".into()),
        },
        kind: SymbolKind::Function,
        name: vec!["answer".into()],
    };
    context.check_key(&key).unwrap();
    let wire = program
        .example_evidence_bytes(&"c".repeat(64), 32 * 1024 * 1024)
        .unwrap()
        .unwrap();
    let native = rava_core::example_evidence::NativeExampleEvidence::decode_for_example(
        &wire,
        32 * 1024 * 1024,
        &key,
    )
    .unwrap();
    let mut operation = rava_source::identity::PublicOperationIdentity {
        snapshot: Some(context.analysis_snapshot().into()),
        key: key.clone(),
    };
    native.check_operation(&operation).unwrap();
    operation.key.module = ModuleIdentity::Standalone {
        domain: Some("Foreign".into()),
    };
    assert!(native.check_operation(&operation).is_err());
    assert!(
        rava_core::example_evidence::NativeExampleEvidence::decode_for_example(
            &wire,
            32 * 1024 * 1024,
            &operation.key,
        )
        .is_err()
    );
    IdentityWireContext::resolved_v2(None)
        .unwrap()
        .check_module(&key.module)
        .unwrap();
    let proof = program.example_evidence().unwrap();
    assert_eq!(proof.base_snapshot(), binding.snapshot());
    assert_eq!(proof.analysis_snapshot(), context.analysis_snapshot());
    assert_ne!(binding.snapshot(), context.analysis_snapshot());
    let other = base
        .prepare_example(example_source(&EXAMPLE.replace("42", "41")))
        .unwrap();
    let other_checked = other.check().unwrap();
    let other_context = other.evidence_context(&binding, &other_checked).unwrap();
    assert_ne!(
        context.analysis_snapshot(),
        other_context.analysis_snapshot()
    );
    assert!(other.evidence_context(&binding, &checked).is_err());
}
#[test]
fn domainless_and_captured_standard_examples_execute_from_retained_sources() {
    let base = package("def main() ret Int =\n  return 0\n", false);
    let prepared = base
        .prepare_example(example_source(
            "domain Documentation\ndef main() ret Int =\n  return 42\n",
        ))
        .unwrap();
    assert_eq!(
        rava_reference::execute(&prepared.compile().unwrap(), Default::default())
            .unwrap()
            .output,
        "42\n"
    );
    assert!(
        base.prepare_example(example_source(
            "domain Documentation\nimport Model as Model\ndef main() ret Int =\n  return 42\n"
        ))
        .is_err()
    );
    let base = package(
        "domain Model\nimport Rava.String as Strings\npublic def answer() ret Nat =\n  return call Strings.grapheme count(of: \"é🌱\")\n",
        true,
    );
    let prepared = base.prepare_example(example_source("domain Documentation\nimport Rava.String as Strings\nimport Model as Model\ndef main() ret Bool =\n  return call Strings.grapheme count(of: \"🌱🌱\") is call Model.answer()\n")).unwrap();
    assert_eq!(
        rava_reference::execute(&prepared.compile().unwrap(), Default::default())
            .unwrap()
            .output,
        "true\n"
    );
}
#[test]
fn standalone_consumer_preserves_private_scope_and_attachment_bounds() {
    let base = package(
        "domain Model\npublic closed type Secret has\n  value of Int\npublic def make() ret Secret =\n  return Secret {value: 42}\ndef hidden() ret Int =\n  return 42\n",
        false,
    );
    for body in [
        "return call Model.hidden()",
        "let secret be call Model.make()\n  return secret.value",
    ] {
        let prepared = base
            .prepare_example(example_source(&format!(
                "domain Documentation\nimport Model as Model\ndef main() ret Int =\n  {body}\n"
            )))
            .unwrap();
        let errors = prepared.compile().unwrap_err();
        assert!(errors.iter().any(|e| {
            e.labels
                .iter()
                .any(|l| l.span.file() == prepared.source().file())
        }));
    }
    let original = base
        .modules
        .values()
        .find(|u| matches!(u.owner(), ModuleIdentity::Standalone { .. }))
        .unwrap()
        .source
        .clone();
    assert!(base.prepare_example(original).is_err());
    for text in [
        "domain Model\ndef main() ret Int =\n  return 0\n",
        "domain Documentation\nimport Absent as Missing\ndef main() ret Int =\n  return 0\n",
        "domain Documentation\nimport Model as Core\ndef main() ret Int =\n  return 0\n",
        "domain Documentation\nimport Model as M\nimport Model as M\ndef main() ret Int =\n  return 0\n",
        "domain Documentation\ndef other() ret Int =\n  return 0\n",
    ] {
        assert!(
            base.prepare_example(example_source(text)).is_err(),
            "{text}"
        );
    }
    for length in [65_536, 65_537] {
        let mut text = "domain Documentation\ndef main() ret Int =\n  return 0\n".to_owned();
        text.extend(std::iter::repeat_n(' ', length - text.len()));
        assert_eq!(
            base.prepare_example(example_source(&text)).is_ok(),
            length == 65_536
        );
    }
}
#[test]
fn retained_example_phases_apply_the_same_live_allowance() {
    let base = package(BASE, false);
    let generated = example_source(EXAMPLE);
    let maximum = external::MAX_METADATA_BYTES;
    let mut low = 0;
    let mut high = maximum;
    while low < high {
        let middle = low + (high - low) / 2;
        if base
            .prepare_example_with_retained(generated.clone(), maximum - middle)
            .is_ok()
        {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    let prepared = base
        .prepare_example_with_retained(generated.clone(), maximum - low)
        .unwrap();
    assert!(
        base.prepare_example_with_retained(generated, maximum - low + 1)
            .is_err()
    );
    let binding = base.checked_analysis_binding(3).unwrap();
    let checked = prepared.check().unwrap();
    assert!(
        base.checked_analysis_binding_with_retained(3, maximum)
            .is_err()
    );
    assert!(prepared.check_with_retained(maximum).is_err());
    assert!(
        prepared
            .evidence_context_with_retained(&binding, &checked, maximum)
            .is_err()
    );
    assert!(prepared.compile_with_retained(maximum).is_err());
    assert!(
        prepared
            .compile_with_evidence_retained(&binding, &checked, maximum)
            .is_err()
    );
    let context = prepared.evidence_context(&binding, &checked).unwrap();
    assert!(context.additional_metadata_bytes() < context.metadata_bytes());
    assert!(checked.metadata_bytes() > checked.owners.metadata_bytes());
}

#[test]
fn standalone_example_diagnostics_use_authored_nominal_aliases() {
    let base = package(
        "domain Model\npublic type Token has\n  value of Int\npublic def make() ret Token =\n  return Token {value: 42}\n",
        false,
    );
    let prepared = base.prepare_example(example_source("domain Documentation\nimport Model as Models\ndef main() ret Bool =\n  return call Models.make()\n")).unwrap();
    let errors = prepared.compile().unwrap_err();
    let rendered = format!("{errors:?}");
    assert!(rendered.contains("Models.Token"), "{rendered}");
    assert!(!rendered.contains("$rava_link$"), "{rendered}");
    assert!(errors.iter().any(|error| {
        error
            .labels
            .iter()
            .any(|l| l.span.file() == prepared.source().file())
    }));
}

#[test]
fn standalone_generic_example_entry_uses_its_authored_name() {
    let base = package(BASE, false);
    let prepared = base
        .prepare_example(example_source(
            "domain Documentation\ndef main with any Item() ret Int =\n  return 42\n",
        ))
        .unwrap();
    let errors = prepared.compile().unwrap_err();
    let rendered = format!("{errors:?}");
    assert!(rendered.contains("Documentation.main"), "{rendered}");
    assert!(!rendered.contains("$rava_link$"), "{rendered}");
}
