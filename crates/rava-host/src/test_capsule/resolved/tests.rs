use super::*;
fn binding() -> Binding2 {
    let source = "def works() ret Bool =\n  return true\n";
    let digest = digest(source.as_bytes());
    let original = OriginalSource2 {
        file: 10,
        revision: 2,
    };
    Binding2 {
        identity_profile: "resolved-v2".into(),
        test: TestIdentity::Symbol(SymbolRef {
            snapshot: "a".repeat(64),
            key: SymbolKey {
                module: ModuleIdentity::Standalone {
                    domain: Some("Tests".into()),
                },
                kind: SymbolKind::Function,
                name: vec!["works".into()],
            },
        }),
        assertion: Assertion::Bool,
        export_digest: "b".repeat(64),
        snapshot: "a".repeat(64),
        toolchain: ToolchainIdentity {
            compiler_digest: "c".repeat(64),
            catalog_digest: "d".repeat(64),
            bundle_digest: "e".repeat(64),
            bridge_digest: "f".repeat(64),
        },
        engine: Engine::Reference,
        target: "aarch64-apple-darwin".into(),
        configuration: Configuration2 {
            canonical: "{}\n".into(),
            digest: super::digest(b"{}\n"),
            catalog_digest: "1".repeat(64),
        },
        compiler_input: Payload::new("{\"version\":2}".into()),
        example_input: None,
        root: RootIdentity {
            path: b"/tmp/rava".to_vec(),
            device: 1,
            inode: 2,
        },
        root_manifest: None,
        mappings: vec![],
        parameters: vec![],
        declaration: Some(Declaration2 {
            source: "2".repeat(64),
            digest: digest.clone(),
            original,
            start: 0,
            end: source.len() as u64,
        }),
        sources: SourceInputs2::from_rows(vec![SourceInput2 {
            kind: SourceKind2::Module,
            key: "2".repeat(64),
            digest,
            original,
            name: "Café.rava".into(),
            text: source.into(),
        }]),
    }
}
#[test]
fn binding_metadata_matches_independent_canonical_projection() {
    let binding = binding();
    let mut expected = serde_json::to_value(&binding).unwrap();
    let object = expected.as_object_mut().unwrap();
    object.insert("schema".into(), serde_json::json!("rava.test-binding"));
    object.insert("version".into(), serde_json::json!(2));
    object.insert("compiler_input".into(),serde_json::json!({"byte_length":binding.compiler_input.text.len(),"sha256":binding.compiler_input.sha256}));
    object.insert("configuration".into(),serde_json::json!({"byte_length":binding.configuration.canonical.len(),"digest":binding.configuration.digest,"catalog_digest":binding.configuration.catalog_digest}));
    for source in expected["sources"].as_array_mut().unwrap() {
        let text = source.as_object_mut().unwrap().remove("text").unwrap();
        source["byte_length"] = serde_json::json!(text.as_str().unwrap().len());
    }
    let wire = rava_source::canonical::encode(&expected, MAX_RESOLVED_METADATA).unwrap();
    assert_eq!(binding.digest(0).unwrap(), digest(&wire));
    let mut charged = 0;
    let actual = records::encode_with_reservation(
        &encoding::Binding(&binding),
        MAX_RESOLVED_METADATA,
        |bytes| {
            charged += bytes;
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(actual, wire);
    assert_eq!(charged, actual.capacity());
}
#[test]
fn resolved_capsule_binds_configuration_and_exact_declaration_original() {
    let capsule = Capsule2::new(binding(), None, 0).unwrap();
    let bytes = capsule.encode(0).unwrap();
    let mut read: Capsule2 = serde_json::from_slice(&bytes).unwrap();
    read.validate(0).unwrap();
    read.binding.declaration.as_mut().unwrap().original.revision += 1;
    assert!(read.validate(0).is_err());
    read.binding.declaration.as_mut().unwrap().original.revision -= 1;
    read.binding.configuration.canonical.push(' ');
    assert!(read.validate(0).is_err());
}
#[test]
fn example_declaration_keeps_the_authored_module_anchor() {
    let mut value = binding();
    let TestIdentity::Symbol(owner) = value.test else {
        unreachable!()
    };
    value.test = TestIdentity::Example(ExampleRef {
        owner,
        example: "works".into(),
    });
    let payload = Payload::new("def main() ret Bool =\n  return true\n".into());
    let generated = SourceInput2 {
        kind: SourceKind2::Example,
        key: "3".repeat(64),
        digest: payload.sha256.clone(),
        original: OriginalSource2 {
            file: 20,
            revision: 0,
        },
        name: "<example>".into(),
        text: payload.text.clone(),
    };
    let generated_anchor = Declaration2 {
        source: generated.key.clone(),
        digest: generated.digest.clone(),
        original: generated.original,
        start: 0,
        end: generated.text.len() as u64,
    };
    value.example_input = Some(payload);
    let mut rows = value.sources.into_rows();
    rows.push(generated);
    value.sources = SourceInputs2::from_rows(rows);
    value.admit(0).unwrap();
    let authored = value.declaration.replace(generated_anchor).unwrap();
    assert!(matches!(
        value.admit(0),
        Err(Error::Invalid("declaration source kind"))
    ));
    value.declaration = Some(authored);
    let mut rows = value.sources.into_rows();
    rows[0].kind = SourceKind2::Manifest;
    rows[0].key = resolved_sources::resolved_manifest_key(&rows[0].digest).unwrap();
    value.declaration.as_mut().unwrap().source = rows[0].key.clone();
    value.sources = SourceInputs2::from_rows(rows);
    assert!(matches!(
        value.admit(0),
        Err(Error::Invalid("declaration range or identity"))
    ));
}

#[test]
fn resolved_metadata_bound_includes_caller_and_temporary_indexes() {
    let mut value = binding();
    value.parameters.push(Parameter {
        label: "files".into(),
        kind: "FileRead".into(),
    });
    let measured = value.admit(0).unwrap();
    assert!(
        value
            .admit(MAX_RESOLVED_METADATA - measured.peak_metadata_bytes)
            .is_ok()
    );
    assert!(
        value
            .admit(MAX_RESOLVED_METADATA - measured.peak_metadata_bytes + 1)
            .is_err()
    );
    value.parameters.push(Parameter {
        label: "files".into(),
        kind: "FileRead".into(),
    });
    assert!(value.admit(0).is_err());
}
#[test]
fn equivalent_source_copies_keep_independent_declaration_selection() {
    let mut value = binding();
    let first = &value.sources.rows()[0];
    let second = SourceInput2 {
        kind: first.kind,
        key: first.key.clone(),
        digest: first.digest.clone(),
        original: OriginalSource2 {
            file: 20,
            revision: 0,
        },
        name: "copy.rava".into(),
        text: first.text.clone(),
    };
    let mut rows = value.sources.into_rows();
    rows.push(second);
    value.sources = SourceInputs2::from_rows(rows);
    value.admit(0).unwrap();
    let first_digest = value.digest(0).unwrap();
    value.declaration.as_mut().unwrap().original = OriginalSource2 {
        file: 20,
        revision: 0,
    };
    value.admit(0).unwrap();
    assert_ne!(first_digest, value.digest(0).unwrap());
    value.root_manifest = Some(OriginalSource2 {
        file: 20,
        revision: 0,
    });
    assert!(value.admit(0).is_err());
}
#[test]
fn borrowed_decoder_accepts_ordinary_json_and_rejects_closed_record_changes() {
    let capsule = Capsule2::new(binding(), None, 0).unwrap();
    let value = serde_json::to_value(&capsule).unwrap();
    let text = serde_json::to_string_pretty(&value)
        .unwrap()
        .replace("\"version\"", "\"ver\\u0073ion\"");
    let decoded = Capsule2::decode(text.as_bytes(), 0).unwrap();
    assert_eq!(decoded.binding_digest, capsule.binding_digest);
    assert_eq!(decoded.binding.sources.rows()[0].name, "Café.rava");
    for case in 0..9 {
        let mut changed = value.clone();
        match case {
            0 => {
                changed.as_object_mut().unwrap().remove("artifact");
            }
            1 => {
                changed["binding"]
                    .as_object_mut()
                    .unwrap()
                    .remove("root_manifest");
            }
            2 => changed["binding"]["configuration"]["unexpected"] = true.into(),
            3 => changed["binding"]["identity_profile"] = "project-v1".into(),
            4 => changed["binding"]["sources"][0]["kind"] = "manifest".into(),
            5 => changed["binding"]["declaration"]["original"]["revision"] = 3.into(),
            6 => changed["binding"]["sources"][0]["original"]["file"] = (-1).into(),
            7 => changed["binding"]["test"]["key"]["module"]["extra"] = 0.into(),
            8 => changed["binding"]["root"]["path"][0] = 256.into(),
            _ => unreachable!(),
        }
        assert!(
            Capsule2::decode(&serde_json::to_vec(&changed).unwrap(), 0).is_err(),
            "case {case}"
        );
    }
    let duplicate = text.replacen("{", "{\"version\":2,", 1);
    assert!(Capsule2::decode(duplicate.as_bytes(), 0).is_err());
}
#[test]
fn decoder_accounts_index_owned_records_and_caller_coexistence() {
    let capsule = Capsule2::new(binding(), None, 0).unwrap();
    let bytes = capsule.encode(0).unwrap();
    let mut low = 0;
    let mut high = MAX_RESOLVED_METADATA;
    while low < high {
        let middle = low + (high - low) / 2;
        if Capsule2::decode(&bytes, middle).is_ok() {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    assert!(low > 0);
    Capsule2::decode(&bytes, low - 1).unwrap();
    assert!(Capsule2::decode(&bytes, low).is_err());
    let retained = capsule.validate(0).unwrap().metadata_bytes;
    assert!(MAX_RESOLVED_METADATA - (low - 1) > retained);
    assert!(Capsule2::decode(&bytes, usize::MAX).is_err());
}
#[test]
fn versioned_resolved_reader_retains_original_rows_and_nullable_manifest() {
    let capsule = Capsule2::new(binding(), None, 0).unwrap();
    let bytes = capsule.encode(0).unwrap();
    let decoded = WorkerCapsule::decode(&bytes, 0).unwrap();
    assert_eq!(decoded.version(), 2);
    assert_eq!(decoded.identity_profile(), "resolved-v2");
    assert_eq!(decoded.binding_digest(), capsule.binding_digest);
    assert_eq!(decoded.binding().manifest, None);
    assert_eq!(
        decoded.binding().declaration.unwrap().original,
        Some(OriginalSource2 {
            file: 10,
            revision: 2
        })
    );
    assert_eq!(
        decoded.binding().sources.next().unwrap().original,
        Some(OriginalSource2 {
            file: 10,
            revision: 2
        })
    );
    assert_eq!(decoded.encode(0).unwrap(), bytes);
    assert!(WorkerCapsule::decode(b"{\"version\":3}", 0).is_err());
}
#[test]
fn worker_pin_and_recheck_are_admitted_alongside_retained_metadata() {
    let mut binding = binding();
    binding.root = RootIdentity::capture(&std::env::temp_dir()).unwrap();
    let capsule = Capsule2::new(binding, None, 0).unwrap();
    let validate = |retained| {
        capsule.validate_worker(
            &capsule.binding.toolchain,
            &capsule.binding.target,
            Engine::Reference,
            None,
            None,
            retained,
        )
    };
    let (pin, receipt) = validate(0).unwrap();
    assert!(
        receipt.metadata_bytes
            >= capsule.validate(0).unwrap().metadata_bytes
                + size_of::<RootPin>()
                + capsule.binding.root.path.len()
    );
    let mut lower = 0;
    let mut upper = MAX_RESOLVED_METADATA;
    while lower < upper {
        let mid = lower + (upper - lower) / 2;
        if validate(mid).is_ok() {
            lower = mid + 1;
        } else {
            upper = mid;
        }
    }
    assert!(lower > 0);
    validate(lower - 1).unwrap();
    assert!(validate(lower).is_err());
    let temporary = size_of::<RootPin>() + capsule.binding.root.path.len();
    capsule
        .recheck_root(&pin, MAX_RESOLVED_METADATA - temporary)
        .unwrap();
    assert!(
        capsule
            .recheck_root(&pin, MAX_RESOLVED_METADATA - temporary + 1)
            .is_err()
    );
}

#[test]
fn binding_hash_stream_accepts_escaped_metadata_within_its_transport_arena() {
    let mut value = binding();
    value.declaration = None;
    let empty_digest = digest(b"");
    value.sources = SourceInputs2::from_rows(
        (1..=350)
            .map(|file| SourceInput2 {
                kind: SourceKind2::Module,
                key: "2".repeat(64),
                digest: empty_digest.clone(),
                original: OriginalSource2 { file, revision: 0 },
                name: "\u{1}".repeat(16_384),
                text: String::new(),
            })
            .collect(),
    );
    assert!(value.admit(0).unwrap().metadata_bytes < MAX_RESOLVED_METADATA);
    let wire_size = records::measured_len(&encoding::Binding(&value), MAX_CAPSULE2_BYTES).unwrap();
    assert!(wire_size > MAX_RESOLVED_METADATA);
    let expected = value.digest(0).unwrap();
    let capsule = Capsule2::new(value, None, 0).unwrap();
    assert_eq!(capsule.binding_digest, expected);
    capsule.validate(0).unwrap();
}

#[test]
fn binding_hash_uses_compact_body_summaries_for_large_captured_sources() {
    let mut value = binding();
    value.declaration = None;
    let text = "x".repeat(17 * 1024 * 1024);
    value.compiler_input = Payload::new(format!("{{\"version\":2,\"source\":\"{text}\"}}"));
    let mut rows = value.sources.into_rows();
    rows[0].digest = digest(text.as_bytes());
    rows[0].text = text;
    value.sources = SourceInputs2::from_rows(rows);
    assert!(
        value.compiler_input.text.len() + value.sources.rows()[0].text.len()
            > MAX_RESOLVED_METADATA
    );
    assert!(records::measured_len(&encoding::Binding(&value), MAX_CAPSULE2_BYTES).unwrap() < 4096);
    let capsule = Capsule2::new(value, None, 0).unwrap();
    capsule.validate(0).unwrap();
}

#[test]
fn streamed_example_key_preserves_the_legacy_canonical_preimage() {
    let modules = [
        ModuleIdentity::Project {
            domain: "App".into(),
        },
        ModuleIdentity::Local {
            instance: "a".repeat(64),
            domain: "App".into(),
        },
        ModuleIdentity::Published {
            instance: "b".repeat(64),
            domain: "App".into(),
        },
        ModuleIdentity::Standalone {
            domain: Some("App".into()),
        },
        ModuleIdentity::Standalone { domain: None },
        ModuleIdentity::Core {
            catalog_digest: "c".repeat(64),
        },
        ModuleIdentity::Standard {
            bundle_digest: "d".repeat(64),
            domain: "Rava.Strings".into(),
        },
    ];
    for module in modules {
        for kind in [
            SymbolKind::Function,
            SymbolKind::Record,
            SymbolKind::Variant,
            SymbolKind::Alias,
            SymbolKind::Noun,
            SymbolKind::Members,
            SymbolKind::Rule,
            SymbolKind::Constant,
            SymbolKind::Field,
            SymbolKind::Case,
            SymbolKind::Builtin,
        ] {
            let owner = SymbolKey {
                module: module.clone(),
                kind,
                name: vec!["Café 🌱".into(), "quoted\"\t\r\n\\\u{1}".into()],
            };
            for example in ["selected example", "escaped 🌱 é\u{8}\u{c}\t\r\n\"\\"] {
                let snapshot = "e".repeat(64);
                let legacy = rava_source::canonical::encode(
                    &serde_json::json!({"snapshot":snapshot,"owner":owner,"example":example}),
                    MAX_METADATA_BYTES,
                )
                .unwrap();
                assert_eq!(legacy.last(), Some(&b'\n'));
                let expected = digest(&legacy);
                assert_eq!(
                    resolved_example_key(&snapshot, &owner, example)
                        .unwrap()
                        .as_slice(),
                    expected.as_bytes()
                );
                assert_ne!(
                    resolved_example_key(&"f".repeat(64), &owner, example)
                        .unwrap()
                        .as_slice(),
                    expected.as_bytes()
                );
                assert_ne!(
                    resolved_example_key(&snapshot, &owner, &format!("{example} changed"))
                        .unwrap()
                        .as_slice(),
                    expected.as_bytes()
                );
            }
        }
    }
}
