use super::*;
use crate::{Limits, NO_PAYLOAD, RECORD_KIND_BASE as R, VARIANT_KIND_BASE as V};
use rava_source::identity::{InlineParameter, InlineType, ModuleIdentity, SymbolKey, SymbolKind};

fn key(name: &str, kind: SymbolKind) -> SymbolKey {
    SymbolKey {
        module: ModuleIdentity::Standalone {
            domain: Some("Example".into()),
        },
        kind,
        name: vec![name.into()],
    }
}
fn primitive() -> InlineType {
    InlineType::Named {
        declaration: SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            kind: SymbolKind::Builtin,
            name: vec!["Int".into()],
        },
        arguments: vec![],
        opaque: false,
    }
}
fn record(runtime: &mut Runtime, kind: u32, name: &str, field: &str, ty: u32, role: u32) {
    runtime.schema_begin(kind, 1).unwrap();
    for scalar in name.chars() {
        runtime.schema_name(kind, None, scalar as u32).unwrap();
    }
    for scalar in field.chars() {
        runtime.schema_name(kind, Some(0), scalar as u32).unwrap();
    }
    runtime.schema_field(kind, 0, ty).unwrap();
    runtime.type_role(kind, role).unwrap();
    for scalar in name.chars() {
        runtime.type_label(kind, scalar as u32).unwrap();
    }
}
fn nominal(
    runtime: &mut Runtime,
    kind: u32,
    name: &str,
    public: bool,
    arguments: Vec<u32>,
    forms: Vec<InlineType>,
) -> InlineType {
    let declaration = key(name, SymbolKind::Record);
    runtime
        .type_nominal(
            kind,
            rava_core::NominalIdentity {
                declaration: declaration.clone(),
                arguments,
                public,
            },
        )
        .unwrap();
    let form = InlineType::Named {
        declaration,
        arguments: forms,
        opaque: false,
    };
    runtime.type_form(kind, form.clone(), None).unwrap();
    form
}
fn identity_runtime() -> Runtime {
    let mut runtime = Runtime::default();
    record(&mut runtime, R, "Secret", "value", 0, 0);
    let secret = nominal(&mut runtime, R, "Secret", false, vec![], vec![]);
    record(&mut runtime, R + 1, "Validated", "value", 0, 12);
    let validated = InlineType::Validated {
        value: Box::new(primitive()),
        rule: key("private sentinel", SymbolKind::Rule),
        fingerprint: "b".repeat(64),
    };
    runtime
        .type_form(R + 1, validated.clone(), Some(false))
        .unwrap();
    record(&mut runtime, R + 2, "Wrapper", "marker", 1, 0);
    let wrapper = nominal(
        &mut runtime,
        R + 2,
        "Wrapper",
        true,
        vec![R, R + 1, R],
        vec![secret.clone(), validated.clone(), secret],
    );
    runtime.variant_schema_begin(V, 1).unwrap();
    for scalar in "Callback".chars() {
        runtime.variant_schema_name(V, None, scalar as u32).unwrap();
    }
    for scalar in "Invalid".chars() {
        runtime
            .variant_schema_name(V, Some(0), scalar as u32)
            .unwrap();
    }
    runtime.variant_schema_case(V, 0, NO_PAYLOAD).unwrap();
    runtime.type_role(V, 5).unwrap();
    for scalar in "Callback".chars() {
        runtime.type_label(V, scalar as u32).unwrap();
    }
    runtime
        .type_form(
            V,
            InlineType::Function {
                parameters: vec![InlineParameter {
                    label: "candidate".into(),
                    ty: validated,
                }],
                result: Box::new(wrapper),
                effects: vec![],
            },
            None,
        )
        .unwrap();
    runtime.seal_schemas().unwrap();
    runtime
}

#[test]
fn public_identity_keeps_outer_arguments_and_hides_private_names_and_rules() {
    let mut runtime = identity_runtime();
    let mut identities = identity::Identities::new();
    let mut builder = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
    let snapshot = "a".repeat(64);
    let identity = identities
        .project(&mut runtime, V, Some(&snapshot), &mut builder)
        .unwrap()
        .unwrap();
    let json = identity.to_json().unwrap().to_string();
    assert!(json.contains("Wrapper"));
    assert!(!json.contains("Secret"));
    assert!(!json.contains("private sentinel"));
    assert!(!json.contains(&"b".repeat(64)));
    assert_eq!(identity.snapshot.as_deref(), Some(snapshot.as_str()));
    let InlineType::Function {
        parameters, result, ..
    } = identity.form
    else {
        panic!("function")
    };
    let InlineType::Named { arguments, .. } = *result else {
        panic!("public wrapper")
    };
    assert!(matches!(parameters[0].ty, InlineType::Opaque { .. }));
    assert_eq!(arguments[0], arguments[2]);
    assert_eq!(parameters[0].ty, arguments[1]);
    assert_ne!(arguments[0], arguments[1]);
}

#[test]
fn missing_snapshot_is_unavailable_but_private_identity_needs_no_source_name() {
    let mut runtime = identity_runtime();
    let mut identities = identity::Identities::new();
    let mut builder = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
    assert!(
        identities
            .project(&mut runtime, R + 2, None, &mut builder)
            .unwrap()
            .is_none()
    );
    let identity = identities
        .project(&mut runtime, R, None, &mut builder)
        .unwrap()
        .unwrap();
    assert!(matches!(identity.form, InlineType::Opaque { .. }));
    assert!(identity.snapshot.is_none());
    assert!(builder.finish().unwrap().facts.iter().any(|fact| matches!(
        fact.value,
        FactValue::EvidenceOmitted {
            cause: OmissionCause::Unavailable,
            ..
        }
    )));
}

fn resolved_identity_runtime(module: ModuleIdentity, public: bool) -> Runtime {
    let mut runtime = Runtime::default();
    record(&mut runtime, R, "Thing", "value", 0, 0);
    let declaration = SymbolKey {
        module,
        kind: SymbolKind::Record,
        name: vec!["Thing".into()],
    };
    runtime
        .type_nominal(
            R,
            rava_core::NominalIdentity {
                declaration: declaration.clone(),
                arguments: vec![],
                public,
            },
        )
        .unwrap();
    runtime
        .type_form(
            R,
            InlineType::Named {
                declaration,
                arguments: vec![],
                opaque: false,
            },
            None,
        )
        .unwrap();
    runtime.seal_schemas().unwrap();
    runtime
}

#[test]
fn resolved_nominal_projection_keeps_instance_identity_without_a_project_snapshot() {
    for module in [
        ModuleIdentity::Local {
            instance: "a".repeat(64),
            domain: "Example".into(),
        },
        ModuleIdentity::Published {
            instance: "b".repeat(64),
            domain: "Example".into(),
        },
    ] {
        let mut runtime = resolved_identity_runtime(module.clone(), true);
        let mut builder = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
        let identity = identity::Identities::new()
            .project(&mut runtime, R, None, &mut builder)
            .unwrap()
            .unwrap();
        assert!(identity.snapshot.is_none());
        let InlineType::Named { declaration, .. } = identity.form else {
            panic!("named identity")
        };
        assert_eq!(declaration.module, module);
        let mut private = resolved_identity_runtime(module.clone(), false);
        let identity = identity::Identities::new()
            .project(&mut private, R, None, &mut builder)
            .unwrap()
            .unwrap();
        assert!(matches!(identity.form, InlineType::Opaque { .. }));
        assert!(identity.snapshot.is_none());
        runtime.limits.steps = Some(runtime.steps + 1);
        assert!(
            identity::Identities::new()
                .project(&mut runtime, R, None, &mut builder)
                .is_err()
        );
    }
}

#[test]
fn bool_observation_precedes_settlement_and_preserves_unknown_fact_origin() {
    let mut runtime = Runtime::default();
    runtime.enter().unwrap();
    let context = ProjectionContext {
        snapshot: None,
        declaration: None,
        operation: None,
    };
    let TestAssertion::Failed(diagnostic) = runtime
        .observe_test_result(0, 1, Assertion::Bool, &context)
        .unwrap()
    else {
        panic!("false assertion")
    };
    assert_eq!(
        diagnostic.explanation.as_ref().unwrap().reason,
        Reason::TestAssertionFalse
    );
    assert!(
        diagnostic
            .explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .all(|fact| fact.origin.is_none())
    );
    assert!(runtime.finish_test(0, 1).is_err());
    runtime.leave(0, 1).unwrap();
    runtime.finish_test(0, 1).unwrap();
    assert_eq!(runtime.live_values(), 0);
    assert!(matches!(
        runtime
            .observe_test_result(1, 1, Assertion::Bool, &context)
            .unwrap(),
        TestAssertion::Passed
    ));
    assert!(
        runtime
            .observe_test_result(0, 2, Assertion::Bool, &context)
            .is_err()
    );
}

#[test]
fn projection_work_and_heap_refusals_preserve_runtime_values() {
    let context = ProjectionContext {
        snapshot: None,
        declaration: None,
        operation: None,
    };
    let mut runtime = Runtime::default();
    runtime.heap_budget = 1;
    assert!(
        runtime
            .observe_test_result(0, 1, Assertion::Bool, &context)
            .is_err()
    );
    assert_eq!(runtime.collection_temporary, 0);
    assert_eq!(runtime.live_values(), 0);
    let mut runtime = identity_runtime();
    runtime.limits = Limits {
        steps: Some(runtime.steps + 1),
        ..runtime.limits
    };
    let mut builder = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
    assert!(
        identity::Identities::new()
            .project(&mut runtime, V, Some(&"a".repeat(64)), &mut builder)
            .is_err()
    );
    assert_eq!(runtime.live_values(), 0);
}

#[test]
fn rule_descriptors_are_bounded_unique_and_frozen_with_types() {
    let mut runtime = Runtime::default();
    let rule = rava_core::RuleMetadata {
        key: key("positive", SymbolKind::Rule),
        fingerprint: "c".repeat(64),
        public: true,
        subject: 0,
    };
    runtime.type_rule(rule.clone()).unwrap();
    assert!(runtime.type_rule(rule.clone()).is_err());
    let mut concrete = rule.clone();
    concrete.subject = 1;
    runtime.type_rule(concrete.clone()).unwrap();
    concrete.subject = 2;
    concrete.public = false;
    assert!(runtime.type_rule(concrete).is_err());
    let mut wrong = rule.clone();
    wrong.key.name = vec!["wrong".into()];
    wrong.subject = R;
    assert!(runtime.type_rule(wrong).is_err());
    assert!(runtime.type_rule_json(&vec![b' '; 65_537]).is_err());
    let mut wire = serde_json::to_value(&rule).unwrap();
    wire["extra"] = true.into();
    assert!(
        runtime
            .type_rule_json(&serde_json::to_vec(&wire).unwrap())
            .is_err()
    );
    runtime.seal_schemas().unwrap();
    let mut late = rule;
    late.key.name = vec!["late".into()];
    assert!(runtime.type_rule(late).is_err());
    assert_eq!(runtime.rules.len(), 2);
}

#[test]
fn rule_metadata_shares_the_existing_aggregate_limit() {
    let mut runtime = Runtime::default();
    runtime.metadata_bytes = 1_048_576 - 1;
    let before = runtime.metadata_bytes;
    assert!(
        runtime
            .type_rule(rava_core::RuleMetadata {
                key: key("positive", SymbolKind::Rule),
                fingerprint: "c".repeat(64),
                public: true,
                subject: 0,
            })
            .is_err()
    );
    assert_eq!(runtime.metadata_bytes, before);
    assert!(runtime.rules.is_empty());
}

#[test]
fn direct_rule_registration_retains_the_same_encoded_limit_as_native_transport() {
    let mut runtime = Runtime::default();
    let rule = rava_core::RuleMetadata {
        key: key(&"\"".repeat(40_000), SymbolKind::Rule),
        fingerprint: "a".repeat(64),
        public: true,
        subject: 0,
    };
    assert!(rule.key.field_bytes(65_536).is_ok());
    assert!(serde_json::to_vec(&rule).unwrap().len() > 65_536);
    let before = runtime.metadata_bytes;
    assert!(runtime.type_rule(rule).is_err());
    assert!(runtime.rules.is_empty());
    assert_eq!(runtime.metadata_bytes, before);
}
