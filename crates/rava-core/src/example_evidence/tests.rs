use super::*;
use serde_json::{Value, json};

#[test]
fn evidence_failures_have_complete_diagnostic_evidence() {
    let source = rava_source::SourceStore::default()
        .add(
            "example.rava",
            b"# example\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    let span = source.span(2..9).unwrap();
    for error in [
        Error::Invalid("The evidence owner differs."),
        Error::Limit {
            maximum: 8,
            observed: 9,
        },
        Error::Allocation,
    ] {
        let diagnostic = error.diagnostic(span);
        let explanation = diagnostic.explanation.as_ref().unwrap();
        explanation.validate().unwrap();
        assert!(explanation.facts.iter().any(|fact| matches!(
            fact.value,
            FactValue::Source {
                byte_offset: Some(2),
                byte_length: Some(7),
                ..
            }
        ) && fact.origin == Some(span)));
    }
}

fn fixture() -> (Value, Vec<u8>) {
    let owner = ModuleIdentity::Standalone {
        domain: Some("Documentation".into()),
    };
    let entry = SymbolKey {
        module: owner.clone(),
        kind: SymbolKind::Function,
        name: vec!["main".into()],
    };
    let mut keys = vec![
        entry.clone(),
        SymbolKey {
            module: owner.clone(),
            kind: SymbolKind::Record,
            name: vec!["Token".into()],
        },
    ];
    keys.sort();
    let base = "a".repeat(64);
    let digest = "b".repeat(64);
    let analysis_bytes = rava_source::canonical::encode(
        &json!({"schema":"rava.documentation-example-analysis","version":1,
        "value":{"base_snapshot":base,"source_digest":digest}}),
        1024,
    )
    .unwrap();
    let analysis = format!("{:x}", Sha256::digest(&analysis_bytes));
    let expected = json!({"schema":SCHEMA,"version":1,"base_snapshot":base,"analysis_snapshot":analysis,
        "binding_digest":"c".repeat(64),"catalog_digest":"d".repeat(64),
        "generated_source":{"name":"example café 😀\t\u{007f}","file":7,"revision":2,"digest":digest,"byte_length":123},
        "generated_owner":owner,"entry":entry,"declarations":keys});
    let header = wire::Header {
        base: &base,
        analysis: &analysis,
        binding: expected["binding_digest"].as_str().unwrap(),
        catalog: expected["catalog_digest"].as_str().unwrap(),
        name: expected["generated_source"]["name"].as_str().unwrap(),
        file: 7,
        revision: 2,
        digest: &digest,
        length: 123,
        owner: &owner,
        entry: &entry,
    };
    let bytes = wire::encode(&header, keys.iter(), MAX_METADATA_BYTES).unwrap();
    (expected, bytes)
}
#[test]
fn table_matches_independent_canonical_record_and_checks_public_identities() {
    let (expected, bytes) = fixture();
    assert_eq!(
        bytes,
        rava_source::canonical::encode(&expected, MAX_BYTES).unwrap()
    );
    let table = NativeExampleEvidence::decode(&bytes, MAX_METADATA_BYTES).unwrap();
    let operation = PublicOperationIdentity {
        snapshot: Some(table.analysis_snapshot().into()),
        key: table.entry().clone(),
    };
    table.check_operation(&operation).unwrap();
    let mut wrong = operation.clone();
    wrong.snapshot = Some("0".repeat(64));
    assert!(table.check_operation(&wrong).is_err());
    wrong = operation.clone();
    wrong.key.name[0] = "foreign".into();
    assert!(table.check_operation(&wrong).is_err());
    wrong.snapshot = None;
    assert!(table.check_operation(&wrong).is_err());
    let value = PublicTypeIdentity {
        snapshot: Some(table.analysis_snapshot().into()),
        form: InlineType::Named {
            declaration: table
                .declarations
                .iter()
                .find(|k| k.kind == SymbolKind::Record)
                .unwrap()
                .clone(),
            arguments: vec![],
            opaque: false,
        },
    };
    table.check_type(&value).unwrap();
}
#[test]
fn table_rejects_identity_inventory_and_canonical_mutations() {
    let (expected, bytes) = fixture();
    for case in 0..12 {
        let mut value = expected.clone();
        match case {
            0 => value["version"] = 2.into(),
            1 => value["extra"] = true.into(),
            2 => value["base_snapshot"] = "0".repeat(64).into(),
            3 => value["analysis_snapshot"] = "0".repeat(64).into(),
            4 => value["generated_source"]["digest"] = "0".repeat(64).into(),
            5 => value["generated_source"]["byte_length"] = 65537.into(),
            6 => value["declarations"].as_array_mut().unwrap().reverse(),
            7 => {
                let first = value["declarations"][0].clone();
                value["declarations"].as_array_mut().unwrap().push(first);
            }
            8 => value["declarations"] = json!([]),
            9 => value["entry"]["name"] = json!(["other"]),
            10 => value["declarations"][1]["module"]["domain"] = "Foreign".into(),
            11 => value["binding_digest"] = "short".into(),
            _ => unreachable!(),
        }
        let altered = rava_source::canonical::encode(&value, MAX_BYTES).unwrap();
        assert!(
            NativeExampleEvidence::decode(&altered, MAX_METADATA_BYTES).is_err(),
            "case {case}"
        );
    }
    assert!(NativeExampleEvidence::decode(&bytes[..bytes.len() - 1], MAX_METADATA_BYTES).is_err());
    assert!(
        NativeExampleEvidence::decode(b"{\"version\":1,\"version\":1}\n", MAX_METADATA_BYTES)
            .is_err()
    );
}
#[test]
fn table_decoder_admits_exact_live_peak_and_releases_its_index() {
    let (_, bytes) = fixture();
    let mut lower = 0;
    let mut upper = MAX_METADATA_BYTES;
    while lower < upper {
        let midpoint = lower + (upper - lower) / 2;
        if NativeExampleEvidence::decode(&bytes, midpoint).is_ok() {
            upper = midpoint;
        } else {
            lower = midpoint + 1;
        }
    }
    let table = NativeExampleEvidence::decode(&bytes, upper).unwrap();
    assert!(table.metadata_bytes() < upper);
    assert!(matches!(
        NativeExampleEvidence::decode(&bytes, upper - 1),
        Err(Error::Limit { .. })
    ));
    assert!(NativeExampleEvidence::decode(&bytes, 0).is_err());
    assert!(NativeExampleEvidence::decode(&bytes, usize::MAX).is_ok());
}

#[test]
fn selected_example_owner_binds_standalone_native_inventory() {
    for domain in [None, Some("Original".into())] {
        let (mut record, _) = fixture();
        let expected = SymbolKey {
            module: ModuleIdentity::Standalone { domain },
            kind: SymbolKind::Function,
            name: vec!["answer".into()],
        };
        let mut declarations: Vec<SymbolKey> =
            serde_json::from_value(record["declarations"].clone()).unwrap();
        declarations.push(expected.clone());
        declarations.sort();
        record["declarations"] = serde_json::to_value(&declarations).unwrap();
        let bytes = rava_source::canonical::encode(&record, MAX_BYTES).unwrap();
        assert!(NativeExampleEvidence::decode(&bytes, MAX_METADATA_BYTES).is_err());
        let table =
            NativeExampleEvidence::decode_for_example(&bytes, MAX_METADATA_BYTES, &expected)
                .unwrap();
        table
            .check_operation(&PublicOperationIdentity {
                snapshot: Some(table.analysis_snapshot().into()),
                key: expected.clone(),
            })
            .unwrap();
        let mut wrong = expected.clone();
        wrong.name = vec!["missing".into()];
        assert!(
            NativeExampleEvidence::decode_for_example(&bytes, MAX_METADATA_BYTES, &wrong).is_err()
        );
        wrong.module = ModuleIdentity::Standalone {
            domain: Some("Foreign".into()),
        };
        wrong.name = expected.name.clone();
        assert!(
            NativeExampleEvidence::decode_for_example(&bytes, MAX_METADATA_BYTES, &wrong).is_err()
        );
        assert!(
            NativeExampleEvidence::decode_for_example(&bytes, MAX_METADATA_BYTES, table.entry())
                .is_err()
        );
        for owner in [
            wrong.module,
            ModuleIdentity::Local {
                instance: "e".repeat(64),
                domain: "Other".into(),
            },
            ModuleIdentity::Published {
                instance: "e".repeat(64),
                domain: "Other".into(),
            },
        ] {
            let mut altered = record.clone();
            let mut extra = declarations.clone();
            extra.push(SymbolKey {
                module: owner,
                kind: SymbolKind::Function,
                name: vec!["extra".into()],
            });
            extra.sort();
            altered["declarations"] = serde_json::to_value(extra).unwrap();
            let bytes = rava_source::canonical::encode(&altered, MAX_BYTES).unwrap();
            assert!(
                NativeExampleEvidence::decode_for_example(&bytes, MAX_METADATA_BYTES, &expected)
                    .is_err()
            );
        }
    }
}

#[test]
fn shared_encoder_admits_capacity_before_emission() {
    let (expected, bytes) = fixture();
    let owner = serde_json::from_value(expected["generated_owner"].clone()).unwrap();
    let entry = serde_json::from_value(expected["entry"].clone()).unwrap();
    let keys: Vec<SymbolKey> = serde_json::from_value(expected["declarations"].clone()).unwrap();
    let header = wire::Header {
        base: expected["base_snapshot"].as_str().unwrap(),
        analysis: expected["analysis_snapshot"].as_str().unwrap(),
        binding: expected["binding_digest"].as_str().unwrap(),
        catalog: expected["catalog_digest"].as_str().unwrap(),
        name: expected["generated_source"]["name"].as_str().unwrap(),
        file: 7,
        revision: 2,
        digest: expected["generated_source"]["digest"].as_str().unwrap(),
        length: 123,
        owner: &owner,
        entry: &entry,
    };
    let mut lower = 0;
    let mut upper = MAX_METADATA_BYTES;
    while lower < upper {
        let midpoint = lower + (upper - lower) / 2;
        if wire::encode(&header, keys.iter(), midpoint).is_ok() {
            upper = midpoint;
        } else {
            lower = midpoint + 1;
        }
    }
    let admitted = wire::encode(&header, keys.iter(), upper).unwrap();
    assert_eq!(admitted, bytes);
    assert_eq!(upper, size_of::<Vec<u8>>() + admitted.capacity());
    assert!(matches!(
        wire::encode(&header, keys.iter(), upper - 1),
        Err(Error::Limit { .. })
    ));
}
