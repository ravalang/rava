use super::*;
use rava_source::{
    SourceLimit, SourceStore,
    identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind},
};

const BODY: &str = "x\r\n🌱é\n";
fn sources() -> (SourceMap, Arc<SourceSnapshot>, Arc<SourceSnapshot>) {
    let mut store = SourceStore::default();
    let a = store
        .add("tests/a.rava", BODY.as_bytes(), SourceLimit::default())
        .unwrap();
    let b = store
        .add("lib/b.rava", b"original import\r\n", SourceLimit::default())
        .unwrap();
    let mut map = SourceMap::new("c".repeat(64)).unwrap();
    map.insert("a".repeat(64), hash(a.text().as_bytes()), a.clone())
        .unwrap();
    map.insert("b".repeat(64), hash(b.text().as_bytes()), b.clone())
        .unwrap();
    (map, a, b)
}
fn diagnostic(a: &SourceSnapshot, b: &SourceSnapshot) -> Diagnostic {
    let mut d = Diagnostic::at("E_TEST", "R001", "test failed", a.span(3..9).unwrap());
    d.labels.push(Label {
        span: b.span(0..8).unwrap(),
        message: "retained import".into(),
        primary: false,
    });
    d.notes.push("bounded note".into());
    d.presentation_clipping.notes.push(false);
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
    d.explanation = Some(Box::new(e));
    d
}
fn portable() -> (SourceMap, Value) {
    let (map, a, b) = sources();
    let mut value = crate::diagnostic_json(&map.sources(), &diagnostic(&a, &b));
    map.into_portable(&mut value).unwrap();
    (map, value)
}
#[test]
fn joins_independent_process_ids_unicode_crlf_and_all_nested_origins() {
    let (child, a, b) = sources();
    let (parent, pa, pb) = sources();
    assert_ne!(a.file(), pa.file());
    let original = diagnostic(&a, &b);
    let mut wire = crate::diagnostic_json(&child.sources(), &original);
    child.into_portable(&mut wire).unwrap();
    assert_eq!(wire["source"], "a".repeat(64));
    assert_eq!(wire["labels"][0]["line"], 2);
    assert_eq!(wire["labels"][0]["end_column"], 3);
    assert_eq!(wire["labels"][0]["end_utf16_column"], 4);
    assert!(wire["explanation"]["facts"][1]["origin"].is_null());
    assert_eq!(
        wire["explanation"]["proposals"][0]["validation"]["source_revisions"][1],
        json!({"source":"b".repeat(64),"source_hash":hash(pb.text().as_bytes())})
    );
    assert!(
        !serde_json::to_string(&wire)
            .unwrap()
            .contains("original import")
    );
    let restored = parent.restore(&wire, "E_TEST", Some("R001")).unwrap();
    assert_eq!(restored, diagnostic(&pa, &pb));
    let human = crate::human(&restored, &parent.sources(), false);
    assert!(human.contains("tests/a.rava"));
    assert!(human.contains("🌱é"));
    parent.into_local(&mut wire).unwrap();
    assert_eq!(wire["labels"][0]["file_id"], pa.file().number());
    assert_eq!(
        wire["explanation"]["facts"][0]["origin"]["file_id"],
        pb.file().number()
    );
    assert_eq!(
        wire["explanation"]["proposals"][0]["edits"][0]["location"]["file_id"],
        pa.file().number()
    );
    wire::validate_diagnostic(&wire).unwrap();
    assert_eq!(
        restore_local(&wire, &parent.sources(), "E_TEST", Some("R001")).unwrap(),
        restored
    );
    let mut spoofed = wire.clone();
    spoofed["labels"][0]["column"] = 99.into();
    assert!(restore_local(&spoofed, &parent.sources(), "E_TEST", Some("R001")).is_err());
}
#[test]
fn rejects_stale_unknown_spoofed_and_mid_codepoint_anchors_transactionally() {
    let (map, valid) = portable();
    for (pointer, mutation) in [
        ("/labels/0/source", json!("d".repeat(64))),
        ("/labels/0/source_hash", json!("d".repeat(64))),
        ("/labels/0/start", json!(4)),
        ("/labels/0/end", json!(999)),
        ("/labels/0/line", json!(7)),
        ("/labels/0/end_utf16_column", json!(2)),
        ("/labels/0/column", Value::Null),
        ("/source", json!("b".repeat(64))),
        (
            "/explanation/facts/0/origin/source_hash",
            json!("e".repeat(64)),
        ),
        (
            "/explanation/proposals/0/edits/0/location/source",
            json!("e".repeat(64)),
        ),
        (
            "/explanation/proposals/0/validation/source_revisions/1/source_hash",
            json!("e".repeat(64)),
        ),
    ] {
        let mut value = valid.clone();
        *value.pointer_mut(pointer).unwrap() = mutation;
        let before = value.clone();
        assert!(map.into_local(&mut value).is_err(), "{pointer}");
        assert_eq!(value, before, "{pointer}");
    }
    assert!(map.restore(&valid, "E_OTHER", Some("R001")).is_err());
    assert!(map.restore(&valid, "E_TEST", None).is_err());
}
#[test]
fn reference_restore_alias_requires_exact_retained_name_and_bytes() {
    let (mut map, a, b) = sources();
    let (_, fresh, fb) = sources();
    let mut value = crate::diagnostic_json(
        &Sources::new([fresh.as_ref(), fb.as_ref()]),
        &diagnostic(&fresh, &fb),
    );
    assert!(map.into_portable(&mut value).is_err());
    map.bind_source(&fresh).unwrap();
    map.bind_source(&fb).unwrap();
    map.into_portable(&mut value).unwrap();
    assert_eq!(
        map.restore(&value, "E_TEST", Some("R001")).unwrap(),
        diagnostic(&a, &b)
    );
    let mut store = SourceStore::default();
    let changed = store
        .add("tests/a.rava", b"changed", SourceLimit::default())
        .unwrap();
    assert!(map.bind_source(&changed).is_err());
    let renamed = store
        .add("different", BODY.as_bytes(), SourceLimit::default())
        .unwrap();
    assert!(map.bind_source(&renamed).is_err());
    let revision = store
        .revise(changed.file(), BODY.as_bytes(), SourceLimit::default())
        .unwrap();
    map.bind_source(&revision).unwrap();
    let mut stale = crate::diagnostic_json(
        &Sources::new([revision.as_ref()]),
        &Diagnostic::at("E_TEST", "R001", "x", revision.span(3..9).unwrap()),
    );
    stale["labels"][0]["revision"] = 0.into();
    assert!(map.into_portable(&mut stale).is_err());
}
#[test]
fn native_table_aliases_are_typed_and_exact() {
    let (mut map, a, _) = sources();
    let table = native::Table {
        sources: vec![native::Source {
            name: a.name().into(),
            file_id: 987654,
            revision: 9,
            hash: hash(a.text().as_bytes()),
            bytes: a.text().len(),
        }],
        ..Default::default()
    };
    map.bind_native(&table).unwrap();
    let mut value = crate::diagnostic_json(
        &Sources::new([a.as_ref()]),
        &Diagnostic::at("E_TEST", "R001", "x", a.span(3..9).unwrap()),
    );
    value["labels"][0]["file_id"] = 987654.into();
    value["labels"][0]["revision"] = 9.into();
    for key in [
        "line",
        "column",
        "utf16_column",
        "end_line",
        "end_column",
        "end_utf16_column",
    ] {
        value["labels"][0][key] = Value::Null;
    }
    value["labels"][0]["source_hash"] = hash(a.text().as_bytes()).into();
    map.into_portable(&mut value).unwrap();
    assert_eq!(value["labels"][0]["end_utf16_column"], 4);
    for field in ["name", "hash", "bytes"] {
        let mut bad = table.clone();
        match field {
            "name" => bad.sources[0].name = "other".into(),
            "hash" => bad.sources[0].hash = "f".repeat(64),
            _ => bad.sources[0].bytes += 1,
        }
        assert!(map.bind_native(&bad).is_err());
    }
}
#[test]
fn binds_project_evidence_identities_to_export_snapshot() {
    let (map, a, _) = sources();
    let ty = PublicTypeIdentity {
        snapshot: Some("c".repeat(64)),
        form: InlineType::Named {
            declaration: SymbolKey {
                module: ModuleIdentity::Project {
                    domain: "App".into(),
                },
                kind: SymbolKind::Record,
                name: vec!["Problem".into()],
            },
            arguments: vec![],
            opaque: false,
        },
    };
    let mut e = Explanation::new(Reason::LibraryFailure);
    e.fact(
        FactValue::FailureReason {
            type_identity: ty,
            case_identity: None,
        },
        None,
    );
    let d = Diagnostic::error("E_TEST", "failure").explained(e);
    let mut value = crate::diagnostic_json(&Sources::new([a.as_ref()]), &d);
    map.into_portable(&mut value).unwrap();
    map.restore(&value, "E_TEST", None).unwrap();
    value["explanation"]["facts"][0]["value"]["type_identity"]["snapshot"] = "d".repeat(64).into();
    assert!(map.into_local(&mut value).is_err());
}
#[test]
fn source_admission_missing_origins_and_transport_bounds() {
    let (mut map, a, _) = sources();
    assert!(
        map.insert("f".repeat(64), "0".repeat(64), a.clone())
            .is_err()
    );
    assert!(
        map.insert("a".repeat(64), hash(a.text().as_bytes()), a.clone())
            .is_err()
    );
    let mut empty =
        crate::diagnostic_json(&map.sources(), &Diagnostic::error("E_TEST", "no origin"));
    map.into_portable(&mut empty).unwrap();
    assert!(empty["source"].is_null());
    assert!(
        map.restore(&empty, "E_TEST", None)
            .unwrap()
            .labels
            .is_empty()
    );
    let before = empty.clone();
    empty["message"] = json!("x".repeat(wire::MAX_ENCODED_BYTES));
    assert_eq!(map.into_local(&mut empty), Err(WireError::Limit));
    let mut unknown = before;
    unknown["extra"] = true.into();
    assert!(map.into_local(&mut unknown).is_err());
}

#[test]
fn replacement_growth_is_admitted_before_copying_in_both_directions() {
    for local in [false, true] {
        let mut store = SourceStore::default();
        let name = if local {
            "n".repeat(16_384)
        } else {
            "n".into()
        };
        let source = store.add(name, b"x", SourceLimit::default()).unwrap();
        let mut map = SourceMap::new("c".repeat(64)).unwrap();
        map.insert("a".repeat(64), hash(b"x"), source.clone())
            .unwrap();
        let mut diagnostic = Diagnostic::at("E_TEST", "R001", "", source.span(0..1).unwrap());
        diagnostic.labels.push(Label {
            span: source.span(0..1).unwrap(),
            message: String::new(),
            primary: false,
        });
        let mut input = crate::diagnostic_json(&map.sources(), &diagnostic);
        if local {
            map.into_portable(&mut input).unwrap();
        }
        let transform = |value: &mut Value| {
            if local {
                map.into_local(value)
            } else {
                map.into_portable(value)
            }
        };
        let mut output = input.clone();
        transform(&mut output).unwrap();
        let growth = encoded_size(&output).unwrap() - encoded_size(&input).unwrap();
        assert!(growth > 0);
        input["message"] =
            json!("x".repeat(wire::MAX_ENCODED_BYTES - encoded_size(&output).unwrap()));
        let mut exact = input.clone();
        transform(&mut exact).unwrap();
        assert_eq!(encoded_size(&exact).unwrap(), wire::MAX_ENCODED_BYTES);
        let mut text = input["message"].as_str().unwrap().to_owned();
        text.push('x');
        input["message"] = text.into();
        assert!(encoded_size(&input).unwrap() < wire::MAX_ENCODED_BYTES);
        let before = input.clone();
        assert_eq!(transform(&mut input), Err(WireError::Limit));
        assert_eq!(input, before);
    }
}

#[test]
fn local_decode_reuses_one_hash_per_immutable_revision() {
    let (map, mut value) = portable();
    map.into_local(&mut value).unwrap();
    let sources = map.sources();
    let decoder = Decoder {
        sources: &sources,
        hashes: RefCell::new(BTreeMap::new()),
    };
    for _ in 0..10 {
        decoder.local_span(&value["labels"][0]).unwrap();
    }
    assert_eq!(decoder.hashes.borrow().len(), 1);
    decoder.local_span(&value["labels"][1]).unwrap();
    assert_eq!(decoder.hashes.borrow().len(), 2);
}

#[test]
fn restoration_preserves_proposal_local_revisions_and_rejects_unrepresentable_empty_set() {
    let (map, a, b) = sources();
    let mut diagnostic = diagnostic(&a, &b);
    let explanation = diagnostic.explanation.as_mut().unwrap();
    explanation.validation_sources.clear();
    let mut second = explanation.proposals[0].clone();
    second.edits[0].span = b.span(0..8).unwrap();
    explanation.proposals.push(second);
    let mut value = crate::diagnostic_json(&map.sources(), &diagnostic);
    map.into_portable(&mut value).unwrap();
    assert_eq!(
        map.restore(&value, "E_TEST", Some("R001")).unwrap(),
        diagnostic
    );
    for proposal in value["explanation"]["proposals"].as_array_mut().unwrap() {
        proposal["validation"]["source_revisions"] = json!([]);
    }
    assert!(map.restore(&value, "E_TEST", Some("R001")).is_err());
}

#[test]
fn equivalent_originals_restore_explicit_names_revisions_and_nested_edits() {
    let (mut map, a, b) = sources();
    let mut store = SourceStore::default();
    let other = store
        .add("copies/other.rava", BODY.as_bytes(), SourceLimit::default())
        .unwrap();
    let key = "a".repeat(64);
    map.bind_equivalent(&key, other.clone()).unwrap();
    let original = diagnostic(&other, &b);
    let mut value = crate::diagnostic_json(&map.sources(), &original);
    map.into_portable(&mut value).unwrap();
    assert_eq!(value["source"], key);
    assert_eq!(value["labels"][0]["end_utf16_column"], 4);
    assert_eq!(
        map.restore(&value, "E_TEST", Some("R001")).unwrap(),
        diagnostic(&a, &b)
    );
    let selected = [SourceSelection {
        key: &key,
        physical: (other.file(), other.revision()),
    }];
    let restored = map
        .restore_at(&value, "E_TEST", Some("R001"), &selected)
        .unwrap();
    assert_eq!(restored, original);
    assert!(crate::human(&restored, &map.sources(), false).contains("copies/other.rava"));
    map.into_local_at(&mut value, &selected).unwrap();
    assert_eq!(value["source"], other.name());
    assert_eq!(value["labels"][0]["file_id"], other.file().number());
    assert_eq!(
        value["explanation"]["proposals"][0]["edits"][0]["location"]["file_id"],
        other.file().number()
    );
    let mut spoof = value.clone();
    spoof["labels"][0]["source"] = a.name().into();
    assert!(map.into_portable(&mut spoof).is_err());
    let later = store
        .revise(other.file(), b"changed", SourceLimit::default())
        .unwrap();
    assert!(map.bind_equivalent(&key, later.clone()).is_err());
    let mut portable = value;
    map.into_portable(&mut portable).unwrap();
    let before = portable.clone();
    let stale = [SourceSelection {
        key: &key,
        physical: (later.file(), later.revision()),
    }];
    assert!(map.into_local_at(&mut portable, &stale).is_err());
    assert_eq!(portable, before);
    let wrong_owner = [SourceSelection {
        key: &key,
        physical: (b.file(), b.revision()),
    }];
    assert!(map.into_local_at(&mut portable, &wrong_owner).is_err());
    assert_eq!(portable, before);
    assert!(map.bind_equivalent(&key, other).is_err());
}

#[test]
fn equivalent_source_native_aliases_preserve_the_captured_original() {
    let (mut map, a, _) = sources();
    let other = SourceStore::default()
        .add("copy/a.rava", BODY.as_bytes(), SourceLimit::default())
        .unwrap();
    let key = "a".repeat(64);
    map.bind_equivalent(&key, other.clone()).unwrap();
    let table = native::Table {
        sources: vec![native::Source {
            name: other.name().into(),
            file_id: 999123,
            revision: 8,
            hash: hash(other.text().as_bytes()),
            bytes: other.text().len(),
        }],
        ..Default::default()
    };
    map.bind_native(&table).unwrap();
    let mut wire = crate::diagnostic_json(
        &map.sources(),
        &Diagnostic::at("E_TEST", "R001", "copy", other.span(3..9).unwrap()),
    );
    wire["labels"][0]["file_id"] = 999123.into();
    wire["labels"][0]["revision"] = 8.into();
    map.into_portable(&mut wire).unwrap();
    let selected = [SourceSelection {
        key: &key,
        physical: (other.file(), other.revision()),
    }];
    let restored = map
        .restore_at(&wire, "E_TEST", Some("R001"), &selected)
        .unwrap();
    assert_eq!(restored.labels[0].span, other.span(3..9).unwrap());
    assert_ne!(restored.labels[0].span.file(), a.file());
}

#[test]
fn same_logical_key_retains_two_equal_revisions_of_one_physical_path() {
    let (mut map, _, b) = sources();
    let mut store = SourceStore::default();
    let first = store
        .add("shared/a.rava", BODY.as_bytes(), SourceLimit::default())
        .unwrap();
    let second = store
        .revise(first.file(), BODY.as_bytes(), SourceLimit::default())
        .unwrap();
    let key = "a".repeat(64);
    for source in [&first, &second] {
        map.bind_equivalent(&key, source.clone()).unwrap();
        map.bind_source(source).unwrap();
    }
    for source in [&first, &second] {
        let mut value = crate::diagnostic_json(&map.sources(), &diagnostic(source, &b));
        map.into_portable(&mut value).unwrap();
        let selected = [SourceSelection {
            key: &key,
            physical: (source.file(), source.revision()),
        }];
        let restored = map
            .restore_at(&value, "E_TEST", Some("R001"), &selected)
            .unwrap();
        assert_eq!(restored, diagnostic(source, &b));
    }
}
