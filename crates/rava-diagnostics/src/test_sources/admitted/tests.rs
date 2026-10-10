use super::*;
use crate::wire::AdmittedValue;
use rava_source::{SourceLimit, SourceStore, configuration::MAX_CONFIGURATION_BYTES};

fn fixture() -> (SourceMap, Value) {
    let mut store = SourceStore::default();
    let a = store
        .add(
            "tests/a.rava",
            "x\r\n🌱é\n".as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let b = store
        .add("lib/b.rava", b"original import\r\n", SourceLimit::default())
        .unwrap();
    let mut map = SourceMap::new("c".repeat(64)).unwrap();
    map.insert("a".repeat(64), hash(a.text().as_bytes()), a.clone())
        .unwrap();
    map.insert("b".repeat(64), hash(b.text().as_bytes()), b.clone())
        .unwrap();
    let mut diagnostic = Diagnostic::at("E_TEST", "R001", "test failed", a.span(3..9).unwrap());
    diagnostic.labels.push(Label {
        span: b.span(0..8).unwrap(),
        message: "retained import".into(),
        primary: false,
    });
    diagnostic.notes.push("bounded note".into());
    diagnostic.presentation_clipping.notes.push(false);
    let mut e = Explanation::new(Reason::LibraryFailure);
    e.fact(
        FactValue::Operation("check".into()),
        Some(b.span(0..8).unwrap()),
    );
    e.fact(
        FactValue::Operation("without producer location".into()),
        None,
    );
    e.causes.push((0, 1));
    e.validation_sources = vec![a.span(0..0).unwrap(), b.span(0..0).unwrap()];
    e.proposals.push(Proposal {
        kind: ProposalKind::Hint,
        preferred: false,
        needs_ownership_check: true,
        message: "use the selected value".into(),
        preview: "ok".into(),
        preview_changes: std::iter::once(0..2).collect(),
        assumption: None,
        edits: vec![SourceEdit {
            span: a.span(3..9).unwrap(),
            replacement: "ok".into(),
        }],
        evidence: vec![0],
        validation: Some((ValidationScope::EnclosingBody, ValidationResult::Checked)),
    });
    diagnostic.explanation = Some(Box::new(e));
    let mut value = crate::diagnostic_json(&map.sources(), &diagnostic);
    map.into_portable(&mut value).unwrap();
    (map, value)
}
fn wire(value: &Value) -> AdmittedValue {
    AdmittedValue::decode(
        &serde_json::to_vec(value).unwrap(),
        wire::MAX_ENCODED_BYTES,
        MAX_CONFIGURATION_BYTES,
    )
    .unwrap()
}
fn compare(map: &SourceMap, value: &Value) {
    let input = wire(value);
    let old = map.restore(value, "E_TEST", Some("R001"));
    let new = map.restore_admitted_at(
        input.root(),
        "E_TEST",
        Some("R001"),
        &[],
        MAX_CONFIGURATION_BYTES - input.metadata_bytes(),
    );
    match (old, new) {
        (Ok(a), Ok(b)) => assert_eq!(&a, b.diagnostic()),
        (Err(_), Err(AdmittedWireError::Wire(_))) => {}
        (a, b) => panic!("restoration parity: {a:?} / {b:?}"),
    }
    assert_eq!(input.value(), value);
}
#[test]
fn portable_originals_match_legacy_across_every_span_and_revision() {
    let (map, value) = fixture();
    compare(&map, &value);
    let input = wire(&value);
    let restored = map
        .restore_admitted_at(
            input.root(),
            "E_TEST",
            Some("R001"),
            &[],
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap();
    let old = map.restore(&value, "E_TEST", Some("R001")).unwrap();
    assert_eq!(
        crate::human(&old, &map.sources(), false),
        crate::human(restored.diagnostic(), &map.sources(), false)
    );
    for pointer in [
        "/labels/0",
        "/labels/1",
        "/explanation/facts/0/origin",
        "/explanation/proposals/0/edits/0/location",
    ] {
        for (field, replacement) in [
            ("source", json!("f".repeat(64))),
            ("source_hash", json!("f".repeat(64))),
            ("start", json!(4)),
            ("end", json!(999)),
            ("line", json!(77)),
            ("column", Value::Null),
            ("utf16_column", json!(5)),
            ("end_line", json!(8)),
            ("end_column", json!(19)),
            ("end_utf16_column", json!(2)),
        ] {
            let mut changed = value.clone();
            changed.pointer_mut(pointer).unwrap()[field] = replacement;
            compare(&map, &changed);
        }
    }
    for pointer in [
        "/source",
        "/explanation/proposals/0/validation/source_revisions/0/source",
        "/explanation/proposals/0/validation/source_revisions/1/source_hash",
    ] {
        let mut changed = value.clone();
        *changed.pointer_mut(pointer).unwrap() = json!("f".repeat(64));
        compare(&map, &changed);
    }
    assert!(
        map.restore_admitted_at(
            input.root(),
            "E_OTHER",
            Some("R001"),
            &[],
            MAX_CONFIGURATION_BYTES
        )
        .is_err()
    );
    assert!(
        map.restore_admitted_at(input.root(), "E_TEST", None, &[], MAX_CONFIGURATION_BYTES)
            .is_err()
    );
}
#[test]
fn malformed_shapes_clipping_proposals_and_native_sites_match_legacy() {
    let (map, valid) = fixture();
    for (pointer, field) in [
        ("", "code"),
        ("/labels/0", "start"),
        ("/explanation", "family"),
        ("/explanation/facts/0", "knowledge"),
        ("/explanation/proposals/0", "evidence"),
        ("/explanation/proposals/0/edits/0", "replacement"),
        ("/explanation/proposals/0/validation", "source_revisions"),
    ] {
        let mut changed = valid.clone();
        changed
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(field);
        compare(&map, &changed);
        let mut changed = valid.clone();
        changed.pointer_mut(pointer).unwrap()["unexpected"] = true.into();
        compare(&map, &changed);
    }
    for (pointer, replacement) in [
        ("/presentation_clipping/notes", json!([])),
        ("/presentation_clipping/message", json!(0)),
        ("/explanation/facts/0/clipped_fields", json!(["/wrong"])),
        ("/explanation/proposals/0/preview_changes", json!([[0, 3]])),
        ("/explanation/proposals/0/preview_changes", json!([[1]])),
        ("/explanation/proposals/0/evidence", json!([2])),
        ("/explanation/proposals/0/kind", json!("other")),
        ("/explanation/proposals/0/kind", json!("example")),
        ("/explanation/schema_version", json!(3)),
        ("/explanation/family", json!("other")),
        ("/explanation/reason", json!("runtime.invariant")),
    ] {
        let mut changed = valid.clone();
        *changed.pointer_mut(pointer).unwrap() = replacement;
        compare(&map, &changed);
    }
    for site in [
        json!({"version":1,"id":1,"operation":"call"}),
        json!({"version":2,"id":1,"operation":"call"}),
        json!({"version":1,"id":0,"operation":"call"}),
        json!({"version":1,"id":1,"operation":null}),
        Value::Null,
    ] {
        let mut changed = valid.clone();
        changed["native_site"] = site;
        compare(&map, &changed);
    }
    let mut changed = valid.clone();
    changed["explanation"] = Value::Null;
    compare(&map, &changed);
    changed["labels"] = json!([]);
    changed["source"] = Value::Null;
    compare(&map, &changed);
}
#[test]
fn validation_revision_reconciliation_preserves_order_and_per_edit_fallback() {
    let (map, valid) = fixture();
    let first = valid["explanation"]["proposals"][0].clone();
    let a = first["validation"]["source_revisions"][0].clone();
    let b = first["validation"]["source_revisions"][1].clone();
    for (one, two) in [
        (json!([a, b]), json!([a, b])),
        (json!([a]), json!([a])),
        (json!([]), json!([])),
        (json!([a]), json!([b])),
        (json!([a, b]), json!([b, a])),
    ] {
        let mut value = valid.clone();
        value["explanation"]["proposals"]
            .as_array_mut()
            .unwrap()
            .push(first.clone());
        value["explanation"]["proposals"][0]["validation"]["source_revisions"] = one;
        value["explanation"]["proposals"][1]["validation"]["source_revisions"] = two;
        value["explanation"]["proposals"][1]["edits"][0]["location"] = value["labels"][1].clone();
        value["explanation"]["proposals"][1]["edits"][0]["location"]
            .as_object_mut()
            .unwrap()
            .remove("message");
        value["explanation"]["proposals"][1]["edits"][0]["location"]
            .as_object_mut()
            .unwrap()
            .remove("primary");
        compare(&map, &value);
    }
}
#[test]
fn causal_cycles_depth_duplicate_and_fifth_parent_limits_match_legacy() {
    let (map, mut valid) = fixture();
    let fact = valid["explanation"]["facts"][0].clone();
    valid["explanation"]["facts"] = Value::Array(vec![fact; 10]);
    for edges in [
        json!([[0, 1], [1, 0]]),
        json!([[0, 1], [0, 1]]),
        json!([[0, 1], [0, 2], [0, 3], [0, 4], [0, 5]]),
        json!([[0, 10]]),
        json!([[0, 0]]),
        json!([[0, 1], [1, 2], [2, 3], [3, 4], [4, 5], [5, 6], [6, 7]]),
        json!([
            [0, 1],
            [1, 2],
            [2, 3],
            [3, 4],
            [4, 5],
            [5, 6],
            [6, 7],
            [7, 8]
        ]),
    ] {
        let mut changed = valid.clone();
        changed["explanation"]["causes"] = edges;
        compare(&map, &changed);
    }
}
fn diagnostic_heap(d: &Diagnostic) -> usize {
    let mut bytes = d.message.len()
        + d.notes.capacity() * size_of::<String>()
        + d.notes.iter().map(String::capacity).sum::<usize>()
        + size_of::<PresentationClipping>()
        + d.presentation_clipping.notes.capacity() * size_of::<bool>()
        + d.labels.capacity() * size_of::<Label>()
        + d.labels.iter().map(|l| l.message.capacity()).sum::<usize>();
    if let Some(e) = &d.explanation {
        bytes += size_of::<Explanation>()
            + e.facts.capacity() * size_of::<Fact>()
            + e.causes.capacity() * size_of::<(usize, usize)>()
            + e.validation_sources.capacity() * size_of::<Span>()
            + e.proposals.capacity() * size_of::<Proposal>();
        for fact in &e.facts {
            bytes += fact.clipped_fields.capacity() * size_of::<String>()
                + fact
                    .clipped_fields
                    .iter()
                    .map(String::capacity)
                    .sum::<usize>();
            let FactValue::Operation(name) = &fact.value else {
                panic!("capacity fixture keeps operation facts");
            };
            bytes += name.capacity();
        }
        for p in &e.proposals {
            bytes += p.message.capacity()
                + p.preview.capacity()
                + p.preview_changes.capacity() * size_of::<std::ops::Range<usize>>()
                + p.assumption.as_ref().map_or(0, String::capacity)
                + p.evidence.capacity() * size_of::<usize>()
                + p.edits.capacity() * size_of::<SourceEdit>()
                + p.edits
                    .iter()
                    .map(|e| e.replacement.capacity())
                    .sum::<usize>();
        }
    }
    bytes
}
#[test]
fn complete_result_and_later_validation_fit_exact_live_allowance() {
    let (map, mut value) = fixture();
    value["explanation"]["facts"][0]["value"]["name"] = "operation ".repeat(800).into();
    value["explanation"]["proposals"][0]["preview"] = "🌱".repeat(1000).into();
    value["explanation"]["proposals"][0]["preview_changes"] = json!([[0, 4000]]);
    value["explanation"]["proposals"][0]["edits"][0]["replacement"] =
        "replacement".repeat(500).into();
    let input = wire(&value);
    let restored = map
        .restore_admitted_at(
            input.root(),
            "E_TEST",
            Some("R001"),
            &[],
            MAX_CONFIGURATION_BYTES - input.metadata_bytes(),
        )
        .unwrap();
    let peak = restored.peak_metadata_bytes();
    let retained = restored.metadata_bytes();
    assert_eq!(
        retained,
        size_of::<AdmittedDiagnostic>() + diagnostic_heap(restored.diagnostic())
    );
    assert!(peak >= retained + WORKSPACE);
    drop(restored);
    for _ in 0..3 {
        let external = MAX_CONFIGURATION_BYTES - peak;
        assert!(external >= input.metadata_bytes());
        let result = map
            .restore_admitted_at(
                input.root(),
                "E_TEST",
                Some("R001"),
                &[],
                MAX_CONFIGURATION_BYTES - external,
            )
            .unwrap();
        assert_eq!(result.metadata_bytes(), retained);
        assert_eq!(result.peak_metadata_bytes(), peak);
        drop(result);
        assert!(
            matches!(map.restore_admitted_at(input.root(),"E_TEST",Some("R001"),&[],peak-1),Err(AdmittedWireError::Limit(limit)) if limit.maximum==peak-1 && limit.observed==peak)
        );
        assert_eq!(input.value(), &value);
    }
}
#[test]
fn equivalent_physical_selection_preserves_exact_original_identity() {
    let (mut map, value) = fixture();
    let original = map.logical_row(&"a".repeat(64)).unwrap().snapshot.clone();
    let copy = SourceStore::default()
        .add(
            "other/a.rava",
            original.text().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    map.bind_equivalent(&"a".repeat(64), copy.clone()).unwrap();
    let key = "a".repeat(64);
    let selection = [SourceSelection {
        key: &key,
        physical: (copy.file(), copy.revision()),
    }];
    let input = wire(&value);
    let result = map
        .restore_admitted_at(
            input.root(),
            "E_TEST",
            Some("R001"),
            &selection,
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap();
    assert_eq!(
        result.diagnostic(),
        &map.restore_at(&value, "E_TEST", Some("R001"), &selection)
            .unwrap()
    );
    assert_eq!(result.diagnostic().labels[0].span.file(), copy.file());
    let wrong = [SourceSelection {
        key: "f",
        physical: (copy.file(), copy.revision()),
    }];
    assert!(
        map.restore_admitted_at(
            input.root(),
            "E_TEST",
            Some("R001"),
            &wrong,
            MAX_CONFIGURATION_BYTES
        )
        .is_err()
    );
    assert!(
        map.restore_admitted_at(
            input.root(),
            "E_TEST",
            Some("R001"),
            &[selection[0], selection[0]],
            MAX_CONFIGURATION_BYTES
        )
        .is_err()
    );
}
#[test]
fn every_typed_fact_restores_once_with_the_legacy_result() {
    let (map, value) = fixture();
    let mut d = map.restore(&value, "E_TEST", Some("R001")).unwrap();
    let e = d.explanation.as_mut().unwrap();
    e.reason = Reason::RuntimeInvariant;
    e.family = e.reason.family();
    e.facts = crate::wire_decode::typed::tests::facts()
        .into_iter()
        .map(|value| Fact {
            value,
            clipped_fields: vec![],
            origin: Some(d.labels[1].span),
            knowledge: Knowledge::Established,
        })
        .collect();
    e.causes.clear();
    e.validate().unwrap();
    let mut input = crate::diagnostic_json(&map.sources(), &d);
    map.into_portable(&mut input).unwrap();
    compare(&map, &input);
    let wire = wire(&input);
    assert_eq!(
        map.restore_admitted_at(
            wire.root(),
            "E_TEST",
            Some("R001"),
            &[],
            MAX_CONFIGURATION_BYTES
        )
        .unwrap()
        .diagnostic()
        .explanation
        .as_ref()
        .unwrap()
        .facts
        .len(),
        44
    );
}
#[test]
fn checked_example_type_case_and_operation_identity_joins_match_legacy() {
    use super::super::evidence::tests::{context, map, value};
    let context = context();
    let sources = map(&context);
    let evidence = sources.with_evidence(&context).unwrap();
    let mut input = value(&context);
    evidence.into_portable(&mut input).unwrap();
    let owned = wire(&input);
    let result = evidence
        .restore_admitted_at(
            owned.root(),
            "E_TEST",
            Some("R001"),
            &[],
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap();
    assert_eq!(
        result.diagnostic(),
        &evidence
            .restore_at(&input, "E_TEST", Some("R001"), &[])
            .unwrap()
    );
    assert!(
        sources
            .restore_admitted_at(
                owned.root(),
                "E_TEST",
                Some("R001"),
                &[],
                MAX_CONFIGURATION_BYTES
            )
            .is_err()
    );
    for pointer in [
        "/explanation/facts/0/value/type_identity/snapshot",
        "/explanation/facts/0/value/case_identity/snapshot",
        "/explanation/facts/1/value/context_type/snapshot",
        "/explanation/facts/1/value/operation/snapshot",
    ] {
        let mut changed = input.clone();
        *changed.pointer_mut(pointer).unwrap() = json!("e".repeat(64));
        let owned = wire(&changed);
        assert!(
            evidence
                .restore_admitted_at(
                    owned.root(),
                    "E_TEST",
                    Some("R001"),
                    &[],
                    MAX_CONFIGURATION_BYTES
                )
                .is_err()
        );
        assert!(
            evidence
                .restore_at(&changed, "E_TEST", Some("R001"), &[])
                .is_err()
        );
    }
    for pointer in [
        "/explanation/facts/0/value/type_identity/form/declaration/name",
        "/explanation/facts/0/value/case_identity/key/name",
        "/explanation/facts/1/value/operation/key/name",
    ] {
        let mut changed = input.clone();
        *changed.pointer_mut(pointer).unwrap() = json!(["foreign"]);
        let owned = wire(&changed);
        assert!(
            evidence
                .restore_admitted_at(
                    owned.root(),
                    "E_TEST",
                    Some("R001"),
                    &[],
                    MAX_CONFIGURATION_BYTES
                )
                .is_err()
        );
    }
}
#[test]
fn escaped_original_names_preserve_virtual_local_wire_limits() {
    let (original, value) = fixture();
    for repeats in [500, 2500] {
        let mut map = SourceMap::new(original.snapshot.clone()).unwrap();
        let mut store = SourceStore::default();
        for row in original.source_rows() {
            let name = format!("{}/{}", "\"🌱".repeat(repeats), row.snapshot.name());
            let source = store
                .add(
                    name.as_str(),
                    row.snapshot.text().as_bytes(),
                    SourceLimit::default(),
                )
                .unwrap();
            map.insert(row.key.clone(), row.digest.clone(), source)
                .unwrap();
        }
        let owned = wire(&value);
        let result = map.restore_admitted_at(
            owned.root(),
            "E_TEST",
            Some("R001"),
            &[],
            MAX_CONFIGURATION_BYTES,
        );
        if repeats == 500 {
            assert!(result.is_ok());
        } else {
            assert!(matches!(
                result,
                Err(AdmittedWireError::Wire(WireError::Limit))
            ));
        }
        compare(&map, &value);
    }
}
