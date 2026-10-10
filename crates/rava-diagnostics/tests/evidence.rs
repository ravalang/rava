use rava_diagnostics::{Sources, diagnostic_json, human, message};
use rava_source::diagnostic::{FactValue, Knowledge, Reason, SourcePresentation};
use rava_source::evidence::{
    EvidenceBuilder, FailureRelation, Natural, ObservationOrigin, OmissionCause,
    PersistenceProgress, PopulationExtent, ServiceProgress, WriteProgress,
};
use rava_source::identity::{
    InlineType, ModuleIdentity, PublicCaseIdentity, PublicTypeIdentity, SymbolKey, SymbolKind,
};
use rava_source::{Diagnostic, Label, SourceLimit, SourceStore};

fn type_identity() -> PublicTypeIdentity {
    PublicTypeIdentity {
        snapshot: None,
        form: InlineType::Named {
            declaration: SymbolKey {
                module: ModuleIdentity::Core {
                    catalog_digest: "a".repeat(64),
                },
                kind: SymbolKind::Variant,
                name: vec!["FileWriteIssue".into()],
            },
            arguments: vec![],
            opaque: false,
        },
    }
}

#[test]
fn empty_fact_lists_still_enforce_the_shared_presentation_budget() {
    for reason in [Reason::LibraryFailure, Reason::TestAssertionFalse] {
        let diagnostic = Diagnostic::error("E_TEST", "m")
            .explained(rava_source::diagnostic::Explanation::new(reason));
        let mut value = diagnostic_json(&Sources::default(), &diagnostic);
        value["notes"] = serde_json::json!(["🦀".repeat(4_096), "🦀".repeat(4_096)]);
        value["presentation_clipping"]["notes"] = serde_json::json!([false, false]);
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(bytes.len() < rava_diagnostics::wire::MAX_ENCODED_BYTES);
        assert!(value["explanation"]["facts"].as_array().unwrap().is_empty());
        assert_eq!(
            rava_diagnostics::wire::decode_diagnostic(&bytes),
            Err(rava_diagnostics::wire::WireError::Limit)
        );
        value["notes"][1] = "🦀".repeat(4_090).into();
        let bytes = serde_json::to_vec(&value).unwrap();
        rava_diagnostics::wire::decode_diagnostic(&bytes).unwrap();
    }
}

#[test]
fn all_nine_fact_variants_have_exact_schema_four_wire_shapes() {
    let mut b = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
    let key = SymbolKey {
        module: ModuleIdentity::Core {
            catalog_digest: "a".repeat(64),
        },
        kind: SymbolKind::Case,
        name: vec!["FileWriteIssue".into(), "Interrupted".into()],
    };
    let values = [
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
    ];
    for value in &values {
        b.push(value, None, Knowledge::Established).unwrap();
    }
    b.omit(OmissionCause::Protected, None).unwrap();
    let d = Diagnostic::error("E_TEST", "The assertion failed.").explained(b.finish().unwrap());
    let json = diagnostic_json(&Sources::default(), &d);
    let streamed =
        rava_diagnostics::wire::encode_diagnostic(&Sources::default(), &d, 65_536).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&streamed).unwrap(),
        json
    );
    assert_eq!(
        rava_diagnostics::wire::decode_diagnostic(&streamed).unwrap(),
        json
    );
    assert_eq!(json["explanation"]["schema_version"], 4);
    let facts = json["explanation"]["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 9);
    assert_eq!(
        facts[0]["value"]["type_identity"],
        serde_json::to_value(type_identity()).unwrap()
    );
    assert_eq!(
        facts[1]["value"],
        serde_json::json!({"kind":"failure_context","operation":null,"origin":"caller","context_type":{"snapshot":null,"form":{"kind":"opaque","token":0}}})
    );
    assert_eq!(
        facts[2]["value"],
        serde_json::json!({"kind":"write_progress","state":{"kind":"partial_write","bytes":"9007199254740993"}})
    );
    assert_eq!(
        facts[3]["value"],
        serde_json::json!({"kind":"service_progress","state":"unknown","receipt_present":false})
    );
    assert_eq!(
        facts[4]["value"],
        serde_json::json!({"kind":"persistence_progress","completed":"written"})
    );
    assert_eq!(facts[5]["value"]["fingerprint"], "b".repeat(64));
    assert_eq!(
        facts[6]["value"],
        serde_json::json!({"kind":"population_observation","visited":"3","satisfied":"2","failed":"1","extent":"prefix","total":null})
    );
    assert_eq!(
        facts[7]["value"],
        serde_json::json!({"kind":"related_failure","relation":"cleanup","root_fact":0})
    );
    assert_eq!(
        facts[8]["value"],
        serde_json::json!({"kind":"evidence_omitted","cause":"protected","amount":null})
    );
    assert!(
        facts
            .iter()
            .all(|f| f["clipped_fields"] == serde_json::json!([]))
    );
    assert_eq!(
        json["presentation_clipping"],
        serde_json::json!({"message":false,"notes":[]})
    );
    let rendered = human(&d, &Sources::default(), false);
    assert!(!rendered.contains(&"b".repeat(64)));
    assert!(rendered.contains("Evidence 1:"));
    for expected in [
        "Reason: FileWriteIssue.Interrupted.",
        "Context: private type (caller).",
        "Write progress: 9007199254740993 bytes written.",
        "Service progress: unknown; receipt absent.",
        "Persistence progress: written.",
        "Rule retains exact result: violated",
        "Population: 3 visited, 2 satisfied, 1 failed; prefix.",
        "Related cleanup failure: evidence 1.",
        "Evidence omitted: protected.",
    ] {
        assert!(rendered.contains(expected), "{expected}: {rendered}");
    }
}

#[test]
fn protected_sources_are_coordinates_only_across_human_machine_and_native_sinks() {
    let mut store = SourceStore::default();
    let source = store
        .add(
            "config.rava",
            "\t秘密_TOKEN\r\n".as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let span = source.span(1..13).unwrap();
    let mut b = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
    b.source_presentation(SourcePresentation::LocationOnly);
    b.push(
        &FactValue::FailureReason {
            type_identity: type_identity(),
            case_identity: None,
        },
        Some(span),
        Knowledge::Established,
    )
    .unwrap();
    b.omit(OmissionCause::Protected, None).unwrap();
    let mut d = Diagnostic::error("E_TEST", "The operation failed.").explained(b.finish().unwrap());
    d.labels.push(Label {
        span,
        message: "operation".into(),
        primary: true,
    });
    let sources = Sources::new([source.as_ref()]);
    let machine = diagnostic_json(&sources, &d);
    assert_eq!(machine["labels"][0]["start"], 1);
    assert_eq!(machine["labels"][0]["end"], 13);
    assert_eq!(machine["labels"][0]["column"], 2);
    for output in [human(&d, &sources, false), message(&d), machine.to_string()] {
        assert!(!output.contains("秘密_TOKEN"));
    }
    let missing = diagnostic_json(&Sources::default(), &d);
    assert_eq!(missing["labels"][0]["file_id"], source.file().number());
    assert!(missing["labels"][0]["line"].is_null());
}

#[test]
fn native_caller_site_preserves_producer_labels_and_absent_fact_origins() {
    use rava_diagnostics::native::{Site, Source, Table};
    let mut store = SourceStore::default();
    let original = store
        .add("producer.rava", b"observed\n", SourceLimit::default())
        .unwrap();
    let call = store
        .add("caller.rava", b"call\n", SourceLimit::default())
        .unwrap();
    let span = original.span(1..4).unwrap();
    let site_span = call.span(0..4).unwrap();
    let mut b = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
    b.push(
        &FactValue::FailureReason {
            type_identity: type_identity(),
            case_identity: None,
        },
        Some(span),
        Knowledge::Established,
    )
    .unwrap();
    b.push(
        &FactValue::WriteProgress {
            state: WriteProgress::CommitUnknown,
        },
        None,
        Knowledge::Incomplete,
    )
    .unwrap();
    let mut d = Diagnostic::error("E_TEST", "Observed failure.").explained(b.finish().unwrap());
    d.labels.push(Label {
        span,
        message: "producer observation".into(),
        primary: true,
    });
    let table = Table {
        version: 1,
        sources: vec![Source {
            name: "caller.rava".into(),
            file_id: call.file().number(),
            revision: 0,
            hash: "c".repeat(64),
            bytes: 5,
        }],
        sites: vec![Site {
            source: 0,
            bytes: 0..4,
            start: call.position(0).unwrap().into(),
            end: call.position(4).unwrap().into(),
            operation: "call".into(),
            excerpt: rava_diagnostics::locate(&call, site_span).unwrap(),
        }],
    };
    let json = table.json(&d, 1);
    assert_eq!(
        json["explanation"]["facts"][0]["origin"]["file_id"],
        original.file().number()
    );
    assert_eq!(json["explanation"]["facts"][0]["origin"]["start"], 1);
    assert!(json["explanation"]["facts"][1]["origin"].is_null());
    assert_eq!(json["labels"][0]["file_id"], original.file().number());
    assert_eq!(json["labels"][0]["primary"], true);
    assert_eq!(json["labels"][0]["message"], "producer observation");
    assert_eq!(json["labels"][1]["file_id"], call.file().number());
    assert_eq!(json["labels"][1]["primary"], false);
    assert_eq!(json["labels"][1]["message"], "reported here");
    d.labels.clear();
    let unknown = table.json(&d, 1);
    assert!(unknown["source"].is_null());
    assert_eq!(unknown["labels"][0]["primary"], false);
    assert!(unknown["explanation"]["facts"][1]["origin"].is_null());
    d.code = "E_HOST_RUNTIME";
    let projected = table.json(&d, 1);
    assert!(projected["source"].is_null());
    assert!(projected["explanation"]["facts"][1]["origin"].is_null());
    let human = table.human(&d, 1, false);
    assert!(human.contains("Reported at"));
    assert!(!human.contains("1 | call"));

    // An execution fault observes the current instruction directly.
    let mut explanation = rava_source::diagnostic::Explanation::new(Reason::RuntimeLimit);
    explanation.fact(FactValue::Operation("call".into()), None);
    explanation.fact(
        FactValue::Budget {
            name: "execution steps".into(),
            maximum: Some(1),
            observed: Some(2),
        },
        None,
    );
    let fault = Diagnostic::error("E_HOST_RUNTIME", "The execution step limit was reached.")
        .explained(explanation);
    let native = table.json(&fault, 1);
    assert_eq!(native["source"], "caller.rava");
    assert_eq!(native["labels"][0]["primary"], true);
    for fact in native["explanation"]["facts"].as_array().unwrap() {
        assert_eq!(fact["origin"]["file_id"], call.file().number());
        assert_eq!(fact["origin"]["start"], 0);
    }
    assert!(!table.human(&fault, 1, false).contains("Reported at"));
}

#[test]
fn legacy_notes_receive_false_flags_while_producer_clipping_is_retained() {
    let mut d = Diagnostic::error("E_TEST", "Report");
    d.notes
        .extend(["bounded static note".into(), "selected clipped text".into()]);
    d.presentation_clipping.notes = vec![false, true];
    d.presentation_clipping.message = true;
    let json = diagnostic_json(&Sources::default(), &d);
    assert_eq!(
        json["presentation_clipping"],
        serde_json::json!({"message":true,"notes":[false,true]})
    );
    d.presentation_clipping.notes.clear();
    assert_eq!(
        diagnostic_json(&Sources::default(), &d)["presentation_clipping"]["notes"],
        serde_json::json!([false, false])
    );
}

#[test]
fn encoded_budget_counts_escaping_and_returns_no_partial_result() {
    use rava_diagnostics::wire::{WireError, encode_diagnostic};
    let source = Sources::default();
    let d = EvidenceBuilder::new(Reason::LibraryFailure)
        .unwrap()
        .finish_diagnostic(
            "E_TEST",
            "Observed failure",
            ["\u{1}".repeat(4096)].iter().map(String::as_str),
        )
        .unwrap();
    let bytes = encode_diagnostic(&source, &d, 65_536).unwrap();
    assert!(bytes.len() > 24_576);
    assert!(serde_json::from_slice::<serde_json::Value>(&bytes).is_ok());
    assert_eq!(encode_diagnostic(&source, &d, bytes.len()).unwrap(), bytes);
    assert_eq!(
        encode_diagnostic(&source, &d, bytes.len() - 1),
        Err(WireError::Limit)
    );
    let unbounded = Diagnostic::error("E_TEST", "\u{1}".repeat(1_000_000));
    assert_eq!(
        encode_diagnostic(&source, &unbounded, 65_536),
        Err(WireError::Limit)
    );
}

fn portable_report() -> serde_json::Value {
    let mut b = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
    b.reason(&type_identity(), None, None).unwrap();
    b.push(
        &FactValue::ServiceProgress {
            state: ServiceProgress::Unknown,
            receipt_present: false,
        },
        None,
        Knowledge::Established,
    )
    .unwrap();
    b.push(
        &FactValue::PopulationObservation {
            visited: Natural::from_u64(2),
            satisfied: Natural::from_u64(1),
            failed: Natural::from_u64(1),
            extent: PopulationExtent::Complete,
            total: Some(Natural::from_u64(2)),
        },
        None,
        Knowledge::Established,
    )
    .unwrap();
    let d = b
        .finish_diagnostic("E_TEST", "The assertion failed.", ["Retained evidence"])
        .unwrap();
    diagnostic_json(&Sources::default(), &d)
}

#[test]
fn schema_four_rejects_unknown_fields_missing_fields_and_semantic_changes() {
    use rava_diagnostics::wire::{decode_diagnostic, validate_diagnostic};
    let valid = portable_report();
    validate_diagnostic(&valid).unwrap();
    for pointer in [
        "",
        "/presentation_clipping",
        "/explanation",
        "/explanation/facts/0",
        "/explanation/facts/0/value",
        "/explanation/facts/0/value/type_identity",
        "/explanation/facts/0/value/type_identity/form",
    ] {
        let object = valid.pointer(pointer).unwrap().as_object().unwrap();
        for key in object.keys() {
            let mut changed = valid.clone();
            changed
                .pointer_mut(pointer)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(key);
            assert!(
                validate_diagnostic(&changed).is_err(),
                "accepted removed {pointer}/{key}"
            );
        }
        let mut changed = valid.clone();
        changed
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unknown".into(), true.into());
        assert!(
            validate_diagnostic(&changed).is_err(),
            "accepted extra {pointer}"
        );
    }
    for (pointer, replacement) in [
        ("/explanation/schema_version", serde_json::json!(3)),
        (
            "/explanation/facts/1/value/state",
            serde_json::json!("acknowledged"),
        ),
        ("/explanation/facts/2/value/visited", serde_json::json!("3")),
        ("/explanation/facts/2/value/total", serde_json::json!(null)),
        (
            "/explanation/facts/2/value/visited",
            serde_json::json!("02"),
        ),
        ("/explanation/facts/2/value/visited", serde_json::json!(2)),
        (
            "/explanation/facts/0/clipped_fields",
            serde_json::json!(["/type_identity"]),
        ),
        ("/presentation_clipping/notes", serde_json::json!([])),
        ("/explanation/causes", serde_json::json!([[0, 1], [1, 0]])),
        ("/explanation/causes", serde_json::json!([[0, 1], [0, 1]])),
        (
            "/explanation/facts/1/value",
            serde_json::json!({"kind":"related_failure", "relation":"cleanup", "root_fact":1}),
        ),
    ] {
        let mut changed = valid.clone();
        *changed.pointer_mut(pointer).unwrap() = replacement;
        assert!(validate_diagnostic(&changed).is_err(), "accepted {pointer}");
    }
    let encoded = serde_json::to_string(&valid).unwrap();
    let duplicate = encoded.replacen("{", "{\"code\":\"shadowed\",", 1);
    assert!(decode_diagnostic(duplicate.as_bytes()).is_err());
    assert!(decode_diagnostic(&vec![b' '; 65_537]).is_err());
}

#[test]
fn encoded_narrowing_retains_reason_and_each_omission_cause() {
    use rava_diagnostics::wire::{decode_diagnostic, encode_narrowed};
    let mut b = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
    b.reason(&type_identity(), None, None).unwrap();
    for _ in 0..3 {
        b.push(
            &FactValue::External {
                operation: "observed".into(),
                detail: "\u{1}".repeat(4096),
            },
            None,
            Knowledge::Established,
        )
        .unwrap();
    }
    b.omit(OmissionCause::Protected, None).unwrap();
    b.omit(OmissionCause::Unavailable, Some(Natural::from_u64(1)))
        .unwrap();
    let mut d = b
        .finish_diagnostic("E_TEST", "The assertion failed.", ["Optional note"])
        .unwrap();
    let bytes = encode_narrowed(&Sources::default(), &mut d, 2000).unwrap();
    assert!(bytes.len() <= 2000);
    let decoded = decode_diagnostic(&bytes).unwrap();
    assert_eq!(decoded["explanation"]["reason"], "library.failure");
    let facts = &d.explanation.as_ref().unwrap().facts;
    assert!(matches!(facts[0].value, FactValue::FailureReason { .. }));
    assert!(
        facts
            .iter()
            .all(|fact| !matches!(fact.value, FactValue::External { .. }))
    );
    let causes: Vec<_> = facts
        .iter()
        .filter_map(|fact| match fact.value {
            FactValue::EvidenceOmitted { cause, .. } => Some(cause),
            _ => None,
        })
        .collect();
    assert_eq!(
        causes,
        [
            OmissionCause::Protected,
            OmissionCause::Unavailable,
            OmissionCause::Limit
        ]
    );
    assert_eq!(diagnostic_json(&Sources::default(), &d), decoded);
    assert!(encode_narrowed(&Sources::default(), &mut d, 8).is_err());
}

#[test]
fn all_35_legacy_fact_shapes_keep_their_machine_representation() {
    let mut explanation = rava_source::diagnostic::Explanation::new(Reason::RuntimeInvariant);
    let values = [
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
    assert_eq!(values.len(), 35);
    for value in values {
        explanation.fact(value, None);
    }
    let d = Diagnostic::error("E_HOST_RUNTIME", "Retained runtime evidence").explained(explanation);
    let sources = Sources::default();
    let bytes = rava_diagnostics::wire::encode_diagnostic(&sources, &d, 65_536).unwrap();
    let value = rava_diagnostics::wire::decode_diagnostic(&bytes).unwrap();
    assert_eq!(value, diagnostic_json(&sources, &d));
}

#[test]
fn unreferenced_rule_results_use_plain_prose_and_keep_fingerprints_in_machine_evidence() {
    let mut builder = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
    builder
        .rule_result("retains exact result", &"f".repeat(64), false, None)
        .unwrap();
    let diagnostic =
        Diagnostic::error("E_TEST", "A rule failed.").explained(builder.finish().unwrap());
    let rendered = human(&diagnostic, &Sources::default(), false);
    assert!(rendered.contains("Rule retains exact result: violated."));
    assert!(!rendered.contains("Evidence 1:"));
    assert!(!rendered.contains(&"f".repeat(64)));
    assert_eq!(
        diagnostic_json(&Sources::default(), &diagnostic)["explanation"]["facts"][0]["value"]["fingerprint"],
        "f".repeat(64)
    );
}
