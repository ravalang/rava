use super::*;
use crate::{
    Sources,
    wire::{AdmittedValue, MAX_ENCODED_BYTES},
};
use rava_source::{Diagnostic, diagnostic::*, evidence::*, identity::*};
use serde_json::json;

fn key() -> SymbolKey {
    SymbolKey {
        module: ModuleIdentity::Core {
            catalog_digest: "a".repeat(64),
        },
        kind: SymbolKind::Case,
        name: vec!["FileWriteIssue".into(), "Interrupted".into()],
    }
}
fn type_identity() -> PublicTypeIdentity {
    PublicTypeIdentity {
        snapshot: None,
        form: InlineType::Named {
            declaration: SymbolKey {
                kind: SymbolKind::Variant,
                name: vec!["FileWriteIssue".into()],
                ..key()
            },
            arguments: vec![],
            opaque: false,
        },
    }
}
pub(crate) fn facts() -> Vec<FactValue> {
    let mut values = vec![
        FactValue::Invariant {
            phase: "public".into(),
            check: "public".into(),
            subject: Some("public".into()),
            expected: Some("public".into()),
            observed: Some("public".into()),
        },
        FactValue::Authority {
            grant: Some("public".into()),
            required: "public".into(),
            available: Some("public".into()),
            state: "public".into(),
        },
        FactValue::Output {
            stage: "public".into(),
            stream: "public".into(),
            requested_bytes: 1,
            written_bytes: 1,
        },
        FactValue::Publication {
            target: "public".into(),
            stage: "public".into(),
            published: true,
        },
        FactValue::Process {
            stage: "public".into(),
            failure: "public".into(),
            executable: "public".into(),
            launched: true,
            exit_code: Some(1),
            signal: Some(1),
            detail_truncated: true,
        },
        FactValue::Document {
            format: "public".into(),
            context: "public".into(),
        },
        FactValue::Bounds {
            domain: "public".into(),
            minimum: Some("public".into()),
            maximum: Some("public".into()),
            observed: "public".into(),
        },
        FactValue::QueryStage {
            operation: "public".into(),
            input: "public".into(),
            output: Some("public".into()),
            row: Some(("label".into(), "String".into())),
        },
        FactValue::Selection {
            path: "public".into(),
            segment: 1,
            owner: "public".into(),
            traversed: vec!["public".into()],
        },
        FactValue::Rule {
            name: "public".into(),
            subject: "public".into(),
        },
        FactValue::Population {
            carrier: "public".into(),
            element: "public".into(),
            counting: "public".into(),
        },
        FactValue::Control {
            operation: "public".into(),
            enclosing: Some("public".into()),
            required_exits: vec!["public".into()],
        },
        FactValue::TypePath(vec!["public".into()]),
        FactValue::Cycle {
            kind: "public".into(),
            nodes: vec!["public".into()],
        },
        FactValue::Effects {
            required: vec!["public".into()],
            available: vec!["public".into()],
        },
        FactValue::Source {
            name: "public".into(),
            byte_offset: Some(1),
            byte_length: Some(1),
        },
        FactValue::Syntax {
            expected: vec!["public".into()],
            found: "public".into(),
        },
        FactValue::Insertion {
            expected: Some("public".into()),
        },
        FactValue::ExpectedType {
            value: "public".into(),
            requirement: "public".into(),
        },
        FactValue::ActualType("public".into()),
        FactValue::Binding {
            name: "public".into(),
            value_type: "public".into(),
            label: Some("public".into()),
        },
        FactValue::Name {
            spelling: "public".into(),
            namespace: "public".into(),
        },
        FactValue::Alternatives {
            namespace: "public".into(),
            owner: Some("public".into()),
            names: vec!["public".into()],
        },
        FactValue::Symbol {
            name: "public".into(),
            namespace: "public".into(),
            value_type: Some("public".into()),
        },
        FactValue::Signature {
            name: "public".into(),
            parameters: vec![("label".into(), "String".into())],
            result: "public".into(),
            effects: vec!["public".into()],
        },
        FactValue::Shape {
            owner: "public".into(),
            members: vec![("label".into(), "String".into())],
        },
        FactValue::Arity {
            role: "public".into(),
            expected: 1,
            actual: 1,
        },
        FactValue::Operation("public".into()),
        FactValue::Cases {
            owner: "public".into(),
            covered: vec!["public".into()],
            missing: vec!["public".into()],
        },
        FactValue::Case {
            name: "public".into(),
            payload: Some("public".into()),
            covered: true,
        },
        FactValue::Labels {
            accepted: vec!["public".into()],
            supplied: vec!["public".into()],
        },
        FactValue::Transfer {
            name: "public".into(),
            path: "public".into(),
            operation: "public".into(),
            action: rava_source::diagnostic::OwnershipAction::Transfer,
            conditional: true,
        },
        FactValue::Budget {
            name: "public".into(),
            maximum: Some(1),
            observed: Some(1),
        },
        FactValue::Requirement {
            rule: "public".into(),
            detail: "public".into(),
        },
        FactValue::External {
            operation: "public".into(),
            detail: "public".into(),
        },
    ];
    let key = key();
    values.extend([
        FactValue::FailureReason {
            type_identity: type_identity(),
            case_identity: Some(PublicCaseIdentity {
                snapshot: None,
                key,
            }),
        },
        FactValue::FailureContext {
            operation: None,
            origin: ObservationOrigin::Caller,
            context_type: PublicTypeIdentity {
                snapshot: None,
                form: InlineType::Opaque { token: 0 },
            },
        },
        FactValue::WriteProgress {
            state: WriteProgress::PartialWrite {
                bytes: Natural::from_decimal("9007199254740993", 100).unwrap(),
            },
        },
        FactValue::ServiceProgress {
            state: ServiceProgress::Unknown,
            receipt_present: false,
        },
        FactValue::PersistenceProgress {
            completed: PersistenceProgress::Written,
        },
        FactValue::RuleResult {
            name: "retains exact result".into(),
            fingerprint: "b".repeat(64),
            passed: false,
        },
        FactValue::PopulationObservation {
            visited: Natural::from_u64(3),
            satisfied: Natural::from_u64(2),
            failed: Natural::from_u64(1),
            extent: PopulationExtent::Prefix,
            total: None,
        },
        FactValue::RelatedFailure {
            relation: FailureRelation::Cleanup,
            root_fact: 0,
        },
    ]);
    values.push(FactValue::EvidenceOmitted {
        cause: OmissionCause::Protected,
        amount: None,
    });
    assert_eq!(values.len(), 44);
    values
}
fn encoded_fact(value: FactValue) -> Value {
    let mut explanation = Explanation::new(Reason::LibraryFailure);
    // RelatedFailure refers to this retained predecessor in the shared fixture.
    explanation.fact(FactValue::Operation("test fact".into()), None);
    explanation.fact(value, None);
    explanation.validate().unwrap();
    let diagnostic = Diagnostic::error("E_TEST", "fact").explained(explanation);
    crate::diagnostic_json(&Sources::default(), &diagnostic)["explanation"]["facts"][1]["value"]
        .clone()
}
fn owner(value: &Value) -> AdmittedValue {
    AdmittedValue::decode(
        &serde_json::to_vec(value).unwrap(),
        MAX_ENCODED_BYTES,
        MAX_CONFIGURATION_BYTES,
    )
    .unwrap()
}
fn parity(value: &Value) {
    let input = owner(value);
    let old = super::super::fact_value(input.value());
    let new = AdmittedFact::decode(input.root(), MAX_CONFIGURATION_BYTES);
    match (old, new) {
        (Ok(old), Ok(new)) => assert_eq!(&old, new.value()),
        (Err(old), Err(ReadError::Wire(new))) => assert_eq!(old, new),
        (old, new) => panic!("fact parity: {old:?} / {new:?}"),
    }
}
#[test]
fn all_44_fact_variants_and_field_errors_preserve_existing_constructor() {
    for fact in facts() {
        let value = encoded_fact(fact.clone());
        let input = owner(&value);
        assert_eq!(
            AdmittedFact::decode(input.root(), MAX_CONFIGURATION_BYTES)
                .unwrap()
                .value(),
            &fact
        );
        parity(&value);
        for key in value.as_object().unwrap().keys() {
            let mut changed = value.clone();
            changed.as_object_mut().unwrap().remove(key);
            parity(&changed);
        }
        let mut changed = value.clone();
        changed["unexpected"] = Value::Null;
        parity(&changed);
    }
}
fn field_parity<T: Field + std::fmt::Debug + PartialEq>(value: &Value) {
    let old = serde_json::from_value::<T>(value.clone());
    let new = T::read(value, &mut Budget::new(MAX_CONFIGURATION_BYTES));
    match (old, new) {
        (Ok(old), Ok(new)) => assert_eq!(old, new),
        (Err(_), Err(ReadError::Wire(WireError::Malformed))) => {}
        (old, new) => panic!("typed parity: {old:?} / {new:?}"),
    }
}
#[test]
fn derived_identity_fields_nulls_tags_and_nested_forms_match() {
    let modules = [
        json!({"origin":"project","domain":"App"}),
        json!({"origin":"local","instance":"b".repeat(64),"domain":"App"}),
        json!({"origin":"published","instance":"c".repeat(64),"domain":"App"}),
        json!({"origin":"standalone","domain":null}),
        json!({"origin":"standalone","domain":"App"}),
        json!({"origin":"core","catalog_digest":"a".repeat(64)}),
        json!({"origin":"standard","bundle_digest":"d".repeat(64),"domain":"Rava.Strings"}),
    ];
    for module in modules {
        field_parity::<ModuleIdentity>(&module);
        for key in module.as_object().unwrap().keys() {
            let mut changed = module.clone();
            changed.as_object_mut().unwrap().remove(key);
            field_parity::<ModuleIdentity>(&changed);
        }
        let mut changed = module.clone();
        changed["extra"] = true.into();
        field_parity::<ModuleIdentity>(&changed);
        let mut changed = module.clone();
        changed["origin"] = "future".into();
        field_parity::<ModuleIdentity>(&changed);
    }
    let symbol = serde_json::to_value(key()).unwrap();
    let forms = [
        json!({"kind":"opaque","token":0}),
        json!({"kind":"parameter","owner":symbol,"ordinal":1}),
        serde_json::to_value(type_identity().form).unwrap(),
        json!({"kind":"function","parameters":[{"label":"from","type":{"kind":"opaque","token":0}}],"result":{"kind":"opaque","token":1},"effects":["FileRead"]}),
        json!({"kind":"validated","value":{"kind":"opaque","token":0},"rule":symbol,"fingerprint":"e".repeat(64)}),
    ];
    for form in forms {
        field_parity::<InlineType>(&form);
        let public = json!({"snapshot":null,"form":form});
        field_parity::<PublicTypeIdentity>(&public);
        let mut changed = public.clone();
        changed.as_object_mut().unwrap().remove("snapshot");
        field_parity::<PublicTypeIdentity>(&changed);
        for key in form.as_object().unwrap().keys() {
            let mut changed = form.clone();
            changed.as_object_mut().unwrap().remove(key);
            field_parity::<InlineType>(&changed);
        }
        let mut changed = form.clone();
        changed["unexpected"] = true.into();
        field_parity::<InlineType>(&changed);
    }
    for snapshot in [Value::Null, json!("b".repeat(64)), json!(17)] {
        let mut public = json!({"snapshot":snapshot,"key":symbol});
        field_parity::<PublicCaseIdentity>(&public);
        field_parity::<PublicOperationIdentity>(&public);
        public.as_object_mut().unwrap().remove("snapshot");
        field_parity::<PublicCaseIdentity>(&public);
        field_parity::<PublicOperationIdentity>(&public);
    }
}
#[test]
fn scalar_boundaries_and_escaped_fields_match_without_error_allocation() {
    for text in [
        "null",
        "true",
        "false",
        "0",
        "-0",
        "-1",
        "1.0",
        "4294967295",
        "4294967296",
        "2147483647",
        "2147483648",
        "-2147483648",
        "-2147483649",
        "18446744073709551615",
        "18446744073709551616",
        "\"name\"",
        "[]",
        "{}",
    ] {
        let value: Value = serde_json::from_str(text).unwrap();
        field_parity::<bool>(&value);
        field_parity::<u32>(&value);
        field_parity::<u64>(&value);
        field_parity::<usize>(&value);
        field_parity::<i32>(&value);
    }
    for raw in [
        r#"{"\u006bind":"operation","na\u006de":"Ana\u0020🌱"}"#,
        r#"{"kind":"failure_context","operation":null,"origin":"caller","context_type":{"snapshot":null,"form":{"kind":"opa\u0071ue","token":0}}}"#,
    ] {
        let input =
            AdmittedValue::decode(raw.as_bytes(), MAX_ENCODED_BYTES, MAX_CONFIGURATION_BYTES)
                .unwrap();
        parity(input.value());
    }
}
#[test]
fn nested_descendant_keeps_wire_owner_separate_and_exact_metadata_stable() {
    let fact = FactValue::Signature {
        name: "operation".repeat(256),
        parameters: (0..64)
            .map(|i| (format!("label {i}"), "String".repeat(64)))
            .collect(),
        result: "Int".into(),
        effects: vec!["FileRead".into()],
    };
    let input =
        owner(&json!({"diagnostics":[{"explanation":{"facts":[{"value":encoded_fact(fact)}]}}]}));
    let view = input
        .root()
        .get("diagnostics")
        .unwrap()
        .at(0)
        .unwrap()
        .get("explanation")
        .unwrap()
        .get("facts")
        .unwrap()
        .at(0)
        .unwrap()
        .get("value")
        .unwrap();
    assert!(view.get("missing").is_none());
    assert!(view.at(0).is_none());
    let value =
        AdmittedFact::decode(view, MAX_CONFIGURATION_BYTES - input.metadata_bytes()).unwrap();
    let peak = value.peak_metadata_bytes();
    let bytes = value.metadata_bytes();
    assert_eq!(peak - bytes, WORKSPACE);
    let FactValue::Signature {
        name,
        parameters,
        result,
        effects,
    } = value.value()
    else {
        panic!()
    };
    let expected = size_of::<AdmittedFact>()
        + name.capacity()
        + result.capacity()
        + parameters.capacity() * size_of::<(String, String)>()
        + parameters
            .iter()
            .map(|(a, b)| a.capacity() + b.capacity())
            .sum::<usize>()
        + effects.capacity() * size_of::<String>()
        + effects.iter().map(String::capacity).sum::<usize>();
    assert_eq!(bytes, expected);
    drop(value);
    for _ in 0..3 {
        let caller = MAX_CONFIGURATION_BYTES - peak;
        assert!(caller >= input.metadata_bytes());
        assert_eq!(
            AdmittedFact::decode(view, MAX_CONFIGURATION_BYTES - caller)
                .unwrap()
                .metadata_bytes(),
            bytes
        );
        assert!(
            matches!(AdmittedFact::decode(view, peak-1), Err(ReadError::Limit(limit)) if limit.maximum == peak-1 && limit.observed == peak)
        );
    }
}
#[test]
fn nested_identity_boxes_fit_exact_peak_through_parser_depth_boundary() {
    let mut form = json!({"kind":"opaque","token":0});
    let mut accepted = 0;
    let mut rejected = 0;
    for _ in 0..130 {
        let value = json!({"kind":"failure_context","operation":null,"origin":"caller","context_type":{"snapshot":null,"form":form}});
        let bytes = serde_json::to_vec(&value).unwrap();
        match AdmittedValue::decode(&bytes, MAX_ENCODED_BYTES, MAX_CONFIGURATION_BYTES) {
            Ok(input) => {
                let fact = AdmittedFact::decode(input.root(), MAX_CONFIGURATION_BYTES).unwrap();
                let FactValue::FailureContext { context_type, .. } = fact.value() else {
                    panic!()
                };
                assert_eq!(
                    fact.metadata_bytes(),
                    size_of::<AdmittedFact>() + inline_heap(&context_type.form)
                );
                let old = super::super::fact_value(input.value()).unwrap();
                assert_eq!(fact.value(), &old);
                let peak = fact.peak_metadata_bytes();
                AdmittedFact::decode(input.root(), peak).unwrap();
                assert!(matches!(
                    AdmittedFact::decode(input.root(), peak - 1),
                    Err(ReadError::Limit(_))
                ));
                accepted += 1;
            }
            Err(ReadError::Wire(WireError::Malformed)) => rejected += 1,
            error => panic!("{error:?}"),
        }
        form = json!({"kind":"function","parameters":[],"result":form,"effects":[]});
    }
    assert!(accepted > 40 && rejected > 0);
}
#[test]
fn natural_capacity_and_malformed_decimal_behavior_are_preserved() {
    for text in ["0", "9007199254740993", "", "00", "-1", "1.0", "12x"] {
        parity(&json!({"kind":"write_progress","state":{"kind":"partial_write","bytes":text}}));
    }
    let input = owner(
        &json!({"kind":"write_progress","state":{"kind":"partial_write","bytes":"9".repeat(2048)}}),
    );
    let value = AdmittedFact::decode(input.root(), MAX_CONFIGURATION_BYTES).unwrap();
    let FactValue::WriteProgress {
        state: WriteProgress::PartialWrite { bytes },
    } = value.value()
    else {
        panic!()
    };
    assert_eq!(
        value.metadata_bytes(),
        size_of::<AdmittedFact>() + bytes.allocation_bytes()
    );
    assert!(bytes.allocation_bytes() >= bytes.decimal_bytes());
}

fn symbol_heap(key: &SymbolKey) -> usize {
    let module = match &key.module {
        ModuleIdentity::Project { domain } => domain.capacity(),
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::capacity),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => instance.capacity() + domain.capacity(),
        ModuleIdentity::Core { catalog_digest } => catalog_digest.capacity(),
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => bundle_digest.capacity() + domain.capacity(),
    };
    module
        + key.name.capacity() * size_of::<String>()
        + key.name.iter().map(String::capacity).sum::<usize>()
}
fn inline_heap(value: &InlineType) -> usize {
    match value {
        InlineType::Opaque { .. } => 0,
        InlineType::Parameter { owner, .. } => symbol_heap(owner),
        InlineType::Named {
            declaration,
            arguments,
            ..
        } => {
            symbol_heap(declaration)
                + arguments.capacity() * size_of::<InlineType>()
                + arguments.iter().map(inline_heap).sum::<usize>()
        }
        InlineType::Function {
            parameters,
            result,
            effects,
        } => {
            parameters.capacity() * size_of::<InlineParameter>()
                + parameters
                    .iter()
                    .map(|p| p.label.capacity() + inline_heap(&p.ty))
                    .sum::<usize>()
                + size_of::<InlineType>()
                + inline_heap(result)
                + effects.capacity() * size_of::<String>()
                + effects.iter().map(String::capacity).sum::<usize>()
        }
        InlineType::Validated {
            value,
            rule,
            fingerprint,
        } => {
            size_of::<InlineType>()
                + inline_heap(value)
                + symbol_heap(rule)
                + fingerprint.capacity()
        }
    }
}
#[test]
fn malformed_identity_children_and_all_symbol_tags_match_derived_serde() {
    for kind in [
        "function", "record", "variant", "alias", "noun", "members", "rule", "constant", "field",
        "case", "builtin", "unknown", "",
    ] {
        let mut symbol = serde_json::to_value(key()).unwrap();
        symbol["kind"] = kind.into();
        field_parity::<SymbolKey>(&symbol);
    }
    for value in [
        Value::Null,
        json!(0),
        json!({}),
        json!([]),
        json!(["valid", 7]),
        json!([null]),
    ] {
        for field in ["name", "kind", "module"] {
            let mut symbol = serde_json::to_value(key()).unwrap();
            symbol[field] = value.clone();
            field_parity::<SymbolKey>(&symbol);
        }
    }
    let mut value = json!({"kind":"function","parameters":[{"label":"from","type":{"kind":"opaque","token":0}}],"result":{"kind":"opaque","token":1},"effects":[]});
    for pointer in [
        "/parameters/0/label",
        "/parameters/0/type",
        "/parameters",
        "/result",
        "/effects",
    ] {
        let mut changed = value.clone();
        *changed.pointer_mut(pointer).unwrap() = json!(17);
        field_parity::<InlineType>(&changed);
    }
    value["parameters"][0]["extra"] = true.into();
    field_parity::<InlineType>(&value);
}

fn sequence_variations<T: Field + std::fmt::Debug + PartialEq>(value: Value) {
    field_parity::<T>(&value);
    let mut short = value.clone();
    short.as_array_mut().unwrap().pop();
    field_parity::<T>(&short);
    let mut long = value;
    long.as_array_mut().unwrap().push(Value::Null);
    field_parity::<T>(&long);
}
#[test]
fn derived_sequence_and_unit_map_representations_preserve_exact_arity() {
    for module in [
        json!(["project", "App"]),
        json!(["local", "b".repeat(64), "App"]),
        json!(["published", "c".repeat(64), "App"]),
        json!(["standalone", null]),
        json!(["standalone", "App"]),
        json!(["core", "a".repeat(64)]),
        json!(["standard", "d".repeat(64), "Rava.Strings"]),
    ] {
        sequence_variations::<ModuleIdentity>(module);
    }
    let symbol = json!([["project", "App"], {"function":null}, ["run"]]);
    sequence_variations::<SymbolKey>(symbol.clone());
    sequence_variations::<InlineParameter>(json!(["from", ["opaque", 0]]));
    for form in [
        json!(["opaque", 0]),
        json!(["named", symbol, [], false]),
        json!(["parameter", symbol, 0]),
        json!([
            "function",
            [["from", ["opaque", 0]]],
            ["opaque", 1],
            ["FileRead"]
        ]),
        json!(["validated", ["opaque", 0], symbol, "b".repeat(64)]),
    ] {
        sequence_variations::<InlineType>(form.clone());
        sequence_variations::<PublicTypeIdentity>(json!([null, form]));
    }
    sequence_variations::<PublicCaseIdentity>(json!([null, symbol]));
    sequence_variations::<PublicOperationIdentity>(json!([null, symbol]));
    for kind in [
        "function", "record", "variant", "alias", "noun", "members", "rule", "constant", "field",
        "case", "builtin", "unknown",
    ] {
        for payload in [Value::Null, json!(false), json!([]), json!({}), json!("")] {
            field_parity::<SymbolKind>(&json!({kind:payload}));
        }
    }
    field_parity::<SymbolKind>(&json!({}));
    field_parity::<SymbolKind>(&json!({"function":null,"record":null}));
    parity(
        &json!({"kind":"failure_context","operation":[null, symbol],"origin":"caller","context_type":[null,["opaque",0]]}),
    );
}
