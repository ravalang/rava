use super::*;

fn generated(store: &mut SourceStore, length: Option<usize>) -> SourceOwnership {
    let mut text = "domain Documentation\ndef main() ret Int =\n  return 42\n".to_owned();
    if let Some(length) = length {
        text.extend(std::iter::repeat_n(' ', length - text.len()));
    }
    let source = store
        .add(
            "documentation.rava",
            text.as_bytes(),
            SourceLimit { max_bytes: 100_000 },
        )
        .unwrap();
    let module = ModuleIdentity::Standalone {
        domain: Some("Documentation".into()),
    };
    SourceOwnership {
        content_digest: hash(text.as_bytes()).to_string(),
        module: module.clone(),
        declarations: vec![SourceDeclaration {
            key: SymbolKey {
                module,
                kind: SymbolKind::Function,
                name: vec!["main".into()],
            },
            kind: SymbolKind::Function,
            declaration_span: source
                .span(text.find("def main").unwrap()..text.len())
                .unwrap(),
        }],
        snapshot: source,
    }
}
fn admission(
    base: SourceOwnership,
    inputs: ResolvedSourceInputs,
    example: SourceOwnership,
    maximum: usize,
) -> Result<SourceOwnershipTable, VerificationError> {
    SourceOwnershipTable::new_resolved_with_example(vec![base], vec![], inputs, example, maximum)
}

#[test]
fn attachment_keeps_original_owner_and_has_one_checked_entry() {
    let (mut store, base, inputs) = fixture();
    let example = generated(&mut store, None);
    let original_key = base.declarations[0].key.clone();
    let example_key = example.declarations[0].key.clone();
    let table = admission(base, inputs, example, usize::MAX).unwrap();
    assert_eq!(
        table.declaration(&original_key).unwrap().key(),
        &original_key
    );
    assert_eq!(table.example().unwrap().entry(), &example_key);
    assert_eq!(table.source_count(), 2);
}

#[test]
fn ordinary_resolved_admission_still_rejects_generated_owners() {
    let (mut store, base, inputs) = fixture();
    let example = generated(&mut store, None);
    assert_eq!(
        SourceOwnershipTable::new_resolved(vec![base, example], vec![], inputs)
            .unwrap_err()
            .1
            .check,
        Check::InvalidSourceOwner
    );
}

#[test]
fn attachment_rejects_substituted_base_generated_identity_and_entry() {
    for case in 0..7 {
        let (mut store, mut base, inputs) = fixture();
        let mut example = generated(&mut store, None);
        match case {
            0 => example.module = base.module.clone(),
            1 => {
                example.module = ModuleIdentity::Standalone {
                    domain: Some("Example".into()),
                };
                example.declarations[0].key.module = example.module.clone();
            }
            2 => example.content_digest = "0".repeat(64),
            3 => example.declarations[0].key.name[0] = "different".into(),
            4 => example.declarations[0].declaration_span = base.declarations[0].declaration_span,
            5 => example.snapshot = base.snapshot.clone(),
            6 => base.content_digest = "0".repeat(64),
            _ => unreachable!(),
        }
        assert!(
            admission(base, inputs, example, usize::MAX).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn attachment_source_limit_has_an_exact_boundary() {
    for size in [65_536, 65_537] {
        let (mut store, base, inputs) = fixture();
        let example = generated(&mut store, Some(size));
        let result = admission(base, inputs, example, usize::MAX);
        assert_eq!(result.is_ok(), size == 65_536);
        if size == 65_537 {
            assert_eq!(
                result.unwrap_err().1.budget,
                Some(("generated example source bytes".into(), 65_536, 65_537))
            );
        }
    }
}

#[test]
fn generated_module_consumes_one_of_the_256_nonstandard_slots() {
    for count in [255, 256] {
        let mut store = SourceStore::default();
        let mut sources = Vec::new();
        let mut mappings = Vec::new();
        let mut files = Vec::new();
        for index in 0..count {
            let domain = format!("Module{index}");
            let path = format!("module{index}.rava");
            let text = format!("domain {domain}\ndef answer() ret Int =\n  return 42\n");
            let snapshot = store
                .add(path.as_str(), text.as_bytes(), SourceLimit::default())
                .unwrap();
            let digest = hash(text.as_bytes());
            mappings.push(json!({"domain":domain,"path":path}));
            files.push(json!({"path":path,"length":text.len(),"digest":digest}));
            sources.push((domain, path, snapshot, digest));
        }
        mappings.sort_by(|a, b| a["domain"].as_str().cmp(&b["domain"].as_str()));
        files.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        let content = encoded(&json!({"schema":"rava.local-content","version":1,"value":{
            "manifest":{"project":{"language":"0.0.1","unicode":"16.0.0","markdown":"commonmark-0.31.2-safe"},
            "package":null,"native":null,"build":null,"standard":[],"dependencies":[],"modules":mappings},"files":files
        }}));
        let instance = Instance::Local {
            local_content_digest: hash(&content),
            semantic_context: SemanticContext {
                language_profile: "0.1/M06-04-tasks".into(),
                standard_bundle_digest: None,
            },
            dependencies: vec![],
        };
        let digest = instance.digest().unwrap();
        let mut inputs = ResolvedSourceInputs {
            root: digest.clone(),
            instances: vec![(digest.clone(), instance)],
            modules: Vec::new(),
            contents: vec![InstanceContent::Local {
                instance: digest.clone(),
                canonical_content: content,
            }],
            source_modules: Vec::new(),
        };
        let owners = sources
            .into_iter()
            .map(|(domain, path, snapshot, source_digest)| {
                let module = ModuleIdentity::Local {
                    instance: digest.to_string(),
                    domain: domain.clone(),
                };
                inputs.modules.push(ModuleId {
                    owner: ModuleOwner::Local {
                        instance: digest.clone(),
                    },
                    domain,
                });
                inputs.source_modules.push(AdmittedSourceModule {
                    module: module.clone(),
                    relative_path: path,
                    length: snapshot.text().len(),
                    source_digest: source_digest.clone(),
                });
                let span = snapshot
                    .span(snapshot.text().find("def answer").unwrap()..snapshot.text().len())
                    .unwrap();
                SourceOwnership {
                    snapshot,
                    content_digest: source_digest.to_string(),
                    module: module.clone(),
                    declarations: vec![SourceDeclaration {
                        key: SymbolKey {
                            module,
                            kind: SymbolKind::Function,
                            name: vec!["answer".into()],
                        },
                        kind: SymbolKind::Function,
                        declaration_span: span,
                    }],
                }
            })
            .collect();
        inputs
            .modules
            .sort_unstable_by(|a, b| a.domain.cmp(&b.domain));
        let example = generated(&mut store, None);
        let result = SourceOwnershipTable::new_resolved_with_example(
            owners,
            vec![],
            inputs,
            example,
            usize::MAX,
        );
        if count == 255 {
            assert!(result.is_ok(), "{result:?}");
        } else {
            assert_eq!(
                result.unwrap_err().1.budget,
                Some(("generated example nonstandard modules".into(), 256, 257))
            );
        }
    }
}

#[test]
fn attachment_admission_accounts_for_transfer_and_revalidation_peak() {
    let run = |maximum| {
        let (mut store, base, inputs) = fixture();
        let example = generated(&mut store, None);
        admission(base, inputs, example, maximum)
    };
    let mut low = 0;
    let mut high = 32 * 1024 * 1024;
    assert!(run(high).is_ok());
    while low < high {
        let middle = low + (high - low) / 2;
        if run(middle).is_ok() {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    let table = run(low).unwrap();
    assert!(table.metadata_bytes() < low);
    assert!(run(low - 1).is_err());
    assert!(run(0).is_err());
}

#[test]
fn standalone_attachment_admits_original_identity_and_rejects_foreign_owner_shapes() {
    let run = |mutation: u8, maximum: usize| {
        let (mut store, mut base, _) = fixture();
        let owner = ModuleIdentity::Standalone {
            domain: Some("Example".into()),
        };
        base.module = owner.clone();
        for declaration in &mut base.declarations {
            declaration.key.module = owner.clone();
        }
        let mut example = generated(&mut store, None);
        let mut sources = vec![base];
        match mutation {
            1 => {
                sources.clear();
            }
            2 => {
                sources.push(sources[0].clone());
            }
            3 => {
                sources[0].module = ModuleIdentity::Project {
                    domain: "Example".into(),
                };
            }
            4 => {
                example.snapshot = sources[0].snapshot.clone();
            }
            5 => {
                example.content_digest = "0".repeat(64);
            }
            _ => {}
        }
        SourceOwnershipTable::new_standalone_with_example(sources, example, maximum)
    };
    let table = run(0, usize::MAX).unwrap();
    assert!(matches!(
        table.sources[0].module,
        ModuleIdentity::Standalone { .. }
    ));
    assert!(table.example().is_some());
    for mutation in 1..=5 {
        assert!(run(mutation, usize::MAX).is_err(), "mutation {mutation}");
    }
    let mut low = 0;
    let mut high = 32 * 1024 * 1024;
    while low < high {
        let middle = low + (high - low) / 2;
        if run(0, middle).is_ok() {
            high = middle
        } else {
            low = middle + 1
        }
    }
    assert!(run(0, low).is_ok());
    assert!(run(0, low - 1).is_err());
}
