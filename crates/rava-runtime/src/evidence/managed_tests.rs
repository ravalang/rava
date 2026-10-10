use super::families::{Declaration, FAMILIES, Family, Shape};
use super::*;
use crate::{Limits, NO_PAYLOAD, VARIANT_KIND_BASE as V};
use rava_source::identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind};

fn key(declaration: Declaration) -> SymbolKey {
    let (module, name, kind) = match declaration {
        Declaration::Core { name, kind } => (
            ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            name,
            kind,
        ),
        Declaration::Standard { domain, name, kind } => (
            ModuleIdentity::Standard {
                bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                domain: domain.into(),
            },
            name,
            kind,
        ),
    };
    SymbolKey {
        module,
        kind,
        name: vec![name.into()],
    }
}
fn identity(
    runtime: &mut Runtime,
    kind: u32,
    key: SymbolKey,
    public: bool,
    arguments: Vec<u32>,
    forms: Vec<InlineType>,
) {
    runtime
        .type_nominal(
            kind,
            rava_core::NominalIdentity {
                declaration: key.clone(),
                arguments,
                public,
            },
        )
        .unwrap();
    runtime
        .type_form(
            kind,
            InlineType::Named {
                declaration: key,
                arguments: forms,
                opaque: false,
            },
            None,
        )
        .unwrap();
}
fn variant(runtime: &mut Runtime, kind: u32, name: &str, cases: &[(&str, Option<u32>)], role: u32) {
    runtime.variant_schema_begin(kind, cases.len()).unwrap();
    for scalar in name.chars() {
        runtime
            .variant_schema_name(kind, None, scalar as u32)
            .unwrap();
    }
    for (index, (name, payload)) in cases.iter().enumerate() {
        for scalar in name.chars() {
            runtime
                .variant_schema_name(kind, Some(index), scalar as u32)
                .unwrap();
        }
        runtime
            .variant_schema_case(kind, index, payload.unwrap_or(NO_PAYLOAD))
            .unwrap();
    }
    runtime.type_role(kind, role).unwrap();
    for scalar in name.chars() {
        runtime.type_label(kind, scalar as u32).unwrap();
    }
}
fn context() -> ProjectionContext<'static> {
    ProjectionContext {
        snapshot: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        declaration: None,
        operation: None,
    }
}
fn projected_cases(diagnostic: &Diagnostic) -> Vec<&str> {
    diagnostic
        .explanation
        .as_ref()
        .unwrap()
        .facts
        .iter()
        .filter_map(|fact| match &fact.value {
            FactValue::FailureReason {
                case_identity: Some(case),
                ..
            } => case.key.name.last().map(String::as_str),
            _ => None,
        })
        .collect()
}

#[test]
fn every_registered_payload_free_family_uses_exact_checked_case_identity() {
    let mut checked = 0;
    for descriptor in FAMILIES {
        let Shape::Variant(cases) = descriptor.shape else {
            continue;
        };
        if cases.iter().any(|case| case.payload.is_some()) {
            continue;
        }
        let mut runtime = Runtime::default();
        let role = if rava_core::resources::shape(descriptor.declaration.name()).is_some() {
            35
        } else if descriptor.family == Family::JsonIssue {
            32
        } else {
            0
        };
        let members: Vec<_> = cases.iter().map(|case| (case.name, None)).collect();
        variant(
            &mut runtime,
            V,
            descriptor.declaration.name(),
            &members,
            role,
        );
        identity(
            &mut runtime,
            V,
            key(descriptor.declaration),
            true,
            vec![],
            vec![],
        );
        runtime.seal_schemas().unwrap();
        runtime.enter().unwrap();
        for (index, case) in cases.iter().enumerate() {
            let value = runtime.new_variant(V, index, 0, NO_PAYLOAD).unwrap();
            let before = (runtime.live_values(), runtime.charged_bytes());
            let diagnostic = runtime
                .project_failure(value, V, "E_TEST", &context())
                .unwrap();
            assert_eq!(projected_cases(&diagnostic), [case.name]);
            assert_eq!((runtime.live_values(), runtime.charged_bytes()), before);
            assert_eq!(diagnostic.explanation.as_ref().unwrap().facts.len(), 1);
            assert!(
                diagnostic
                    .explanation
                    .as_ref()
                    .unwrap()
                    .facts
                    .iter()
                    .all(|fact| fact.origin.is_none())
            );
            checked += 1;
        }
        runtime.leave(0, 2).unwrap();
        runtime.finish_test(0, 2).unwrap();
    }
    assert!(
        checked >= 40,
        "payload-free case coverage changed: {checked}"
    );
}

#[test]
fn project_spelling_cannot_select_core_adapter_and_private_case_names_remain_opaque() {
    for public in [true, false] {
        let mut runtime = Runtime::default();
        variant(
            &mut runtime,
            V,
            "ArithmeticIssue",
            &[("PrivateSentinel", None)],
            0,
        );
        identity(
            &mut runtime,
            V,
            SymbolKey {
                module: ModuleIdentity::Project {
                    domain: "Core".into(),
                },
                kind: SymbolKind::Variant,
                name: vec!["ArithmeticIssue".into()],
            },
            public,
            vec![],
            vec![],
        );
        runtime.seal_schemas().unwrap();
        runtime.enter().unwrap();
        let value = runtime.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
        let diagnostic = runtime
            .project_failure(value, V, "E_TEST", &context())
            .unwrap();
        assert!(projected_cases(&diagnostic).is_empty());
        let rendered =
            rava_diagnostics::diagnostic_json(&rava_diagnostics::Sources::default(), &diagnostic)
                .to_string();
        assert!(!rendered.contains("PrivateSentinel"));
        if !public {
            assert!(!rendered.contains("ArithmeticIssue"));
        }
        runtime.leave(0, 2).unwrap();
        runtime.finish_test(0, 2).unwrap();
    }
}

#[test]
fn scalar_failure_has_no_fabricated_case_or_disclosed_content() {
    let mut runtime = Runtime::default();
    runtime.seal_schemas().unwrap();
    runtime.enter().unwrap();
    let value = runtime
        .allocate_string("private scalar sentinel".into())
        .unwrap();
    let diagnostic = runtime
        .project_failure(value, 4, "E_TEST", &context())
        .unwrap();
    assert!(projected_cases(&diagnostic).is_empty());
    let rendered =
        rava_diagnostics::diagnostic_json(&rava_diagnostics::Sources::default(), &diagnostic)
            .to_string();
    assert!(!rendered.contains("private scalar sentinel"));
    assert!(rendered.contains("String"));
    runtime.leave(0, 2).unwrap();
    runtime.finish_test(0, 2).unwrap();
}

#[test]
fn managed_projection_refusal_restores_scratch_and_preserves_input() {
    let mut runtime = Runtime::default();
    runtime.seal_schemas().unwrap();
    runtime.enter().unwrap();
    let value = runtime.allocate_string("retained".into()).unwrap();
    let before = (
        runtime.live_values(),
        runtime.charged_bytes(),
        runtime.collection_temporary,
    );
    runtime.limits.steps = Some(runtime.steps + 1);
    assert!(
        runtime
            .project_failure(value, 4, "E_TEST", &context())
            .is_err()
    );
    assert_eq!(
        (
            runtime.live_values(),
            runtime.charged_bytes(),
            runtime.collection_temporary
        ),
        before
    );
    assert_eq!(runtime.get_string(value).unwrap(), "retained");
    runtime.limits = Limits::default();
    runtime.heap_budget = runtime.charged_bytes() + 16;
    assert!(
        runtime
            .project_failure(value, 4, "E_TEST", &context())
            .is_err()
    );
    assert_eq!(
        (
            runtime.live_values(),
            runtime.charged_bytes(),
            runtime.collection_temporary
        ),
        before
    );
}

fn record(runtime: &mut Runtime, kind: u32, name: &str, fields: &[(&str, u32)], role: u32) {
    runtime.schema_begin(kind, fields.len()).unwrap();
    for scalar in name.chars() {
        runtime.schema_name(kind, None, scalar as u32).unwrap();
    }
    for (index, (name, ty)) in fields.iter().enumerate() {
        for scalar in name.chars() {
            runtime
                .schema_name(kind, Some(index), scalar as u32)
                .unwrap();
        }
        runtime.schema_field(kind, index, *ty).unwrap();
    }
    runtime.type_role(kind, role).unwrap();
    for scalar in name.chars() {
        runtime.type_label(kind, scalar as u32).unwrap();
    }
}
fn scalar(name: &str) -> InlineType {
    InlineType::Named {
        declaration: SymbolKey {
            module: ModuleIdentity::Core {
                catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
            },
            kind: SymbolKind::Builtin,
            name: vec![name.into()],
        },
        arguments: vec![],
        opaque: false,
    }
}

#[test]
fn standard_failure_unwraps_reason_and_actual_caller_context_without_disclosing_values() {
    let mut runtime = Runtime::default();
    variant(
        &mut runtime,
        V,
        "ArithmeticIssue",
        &[("DivisionByZero", None)],
        0,
    );
    let reason_key = key(Declaration::Core {
        name: "ArithmeticIssue",
        kind: SymbolKind::Builtin,
    });
    identity(&mut runtime, V, reason_key.clone(), true, vec![], vec![]);
    let wrapper = crate::RECORD_KIND_BASE;
    record(
        &mut runtime,
        wrapper,
        "Failure",
        &[("reason", V), ("context", 4)],
        0,
    );
    identity(
        &mut runtime,
        wrapper,
        key(Declaration::Standard {
            domain: "Rava.Failure",
            name: "Failure",
            kind: SymbolKind::Record,
        }),
        true,
        vec![V, 4],
        vec![
            InlineType::Named {
                declaration: reason_key,
                arguments: vec![],
                opaque: false,
            },
            scalar("String"),
        ],
    );
    runtime.seal_schemas().unwrap();
    runtime.enter().unwrap();
    let reason = runtime.new_variant(V, 0, 0, NO_PAYLOAD).unwrap();
    let secret = runtime
        .allocate_string("secret context sentinel".into())
        .unwrap();
    let value = runtime.build_record(wrapper, &[reason, secret]).unwrap();
    let diagnostic = runtime
        .project_failure(value, wrapper, "E_TEST", &context())
        .unwrap();
    assert_eq!(projected_cases(&diagnostic), ["DivisionByZero"]);
    let facts = &diagnostic.explanation.as_ref().unwrap().facts;
    assert!(matches!(facts[0].value, FactValue::FailureReason { .. }));
    assert!(matches!(
        facts[1].value,
        FactValue::FailureContext {
            operation: None,
            origin: rava_source::evidence::ObservationOrigin::Caller,
            ..
        }
    ));
    let encoded =
        rava_diagnostics::diagnostic_json(&rava_diagnostics::Sources::default(), &diagnostic)
            .to_string();
    assert!(!encoded.contains("secret context sentinel"));
    assert_eq!(
        runtime.get_string(secret).unwrap(),
        "secret context sentinel"
    );
    runtime.leave(0, 2).unwrap();
    runtime.finish_test(0, 2).unwrap();
}

#[test]
fn standard_argument_indexes_are_exact_and_huge_quantities_stop_before_decimal_expansion() {
    let mut runtime = Runtime::default();
    let natural = crate::RECORD_KIND_BASE;
    record(&mut runtime, natural, "Nat", &[("value", 0)], 6);
    identity(
        &mut runtime,
        natural,
        key(Declaration::Core {
            name: "Nat",
            kind: SymbolKind::Builtin,
        }),
        true,
        vec![],
        vec![],
    );
    let index = crate::RECORD_KIND_BASE + 1;
    record(&mut runtime, index, "Index", &[("value", natural)], 7);
    identity(
        &mut runtime,
        index,
        key(Declaration::Core {
            name: "Index",
            kind: SymbolKind::Builtin,
        }),
        true,
        vec![],
        vec![],
    );
    variant(
        &mut runtime,
        V,
        "ArgumentIssue",
        &[
            ("TooMany", None),
            ("TooLarge", None),
            ("ContainsNul", Some(index)),
            ("InvalidEncoding", Some(index)),
        ],
        0,
    );
    identity(
        &mut runtime,
        V,
        key(Declaration::Standard {
            domain: "Rava.Arguments",
            name: "ArgumentIssue",
            kind: SymbolKind::Variant,
        }),
        true,
        vec![],
        vec![],
    );
    runtime.seal_schemas().unwrap();
    runtime.enter().unwrap();
    for (number, expected) in [
        (
            num_bigint::BigInt::from(9_007_199_254_740_993u64),
            Some("9007199254740993"),
        ),
        (num_bigint::BigInt::from(1u8) << 200_000, None),
    ] {
        let number = runtime.allocate(number).unwrap();
        let natural = runtime.build_record(natural, &[number]).unwrap();
        let wrapped = runtime.build_record(index, &[natural]).unwrap();
        let value = runtime.new_variant(V, 2, wrapped, index).unwrap();
        let before = runtime.steps;
        let diagnostic = runtime
            .project_failure(value, V, "E_TEST", &context())
            .unwrap();
        assert_eq!(projected_cases(&diagnostic), ["ContainsNul"]);
        let facts = &diagnostic.explanation.as_ref().unwrap().facts;
        if let Some(expected) = expected {
            assert!(
                facts.iter().any(
                    |f| matches!(&f.value,FactValue::Bounds{observed,..}if observed==expected)
                )
            );
        } else {
            assert!(facts.iter().any(|f| matches!(
                f.value,
                FactValue::EvidenceOmitted {
                    cause: OmissionCause::Limit,
                    ..
                }
            )));
            assert!(
                runtime.steps - before < 10_000,
                "oversized quantity was traversed"
            );
        }
    }
    runtime.leave(0, 2).unwrap();
    runtime.finish_test(0, 2).unwrap();
}
