use super::*;
use crate::verification::Check;
use rava_source::{
    SourceLimit, SourceStore,
    package_identity::{Digest, Instance, ModuleId, ModuleOwner, SemanticContext},
};
use serde_json::json;
use sha2::Digest as _;
#[path = "resolved_tests/query.rs"]
mod query;

fn clone_content(content: &InstanceContent) -> InstanceContent {
    match content {
        InstanceContent::Local {
            instance,
            canonical_content,
        } => InstanceContent::Local {
            instance: instance.clone(),
            canonical_content: canonical_content.clone(),
        },
        InstanceContent::Published {
            instance,
            canonical_payload_index,
            canonical_manifest,
        } => InstanceContent::Published {
            instance: instance.clone(),
            canonical_payload_index: canonical_payload_index.clone(),
            canonical_manifest: canonical_manifest.clone(),
        },
    }
}
impl Clone for ResolvedSourceInputs {
    fn clone(&self) -> Self {
        Self {
            root: self.root.clone(),
            instances: self.instances.clone(),
            modules: self.modules.clone(),
            contents: self.contents.iter().map(clone_content).collect(),
            source_modules: self.source_modules.clone(),
        }
    }
}

fn hash(bytes: &[u8]) -> Digest {
    Digest::parse(&format!("{:x}", Sha256::digest(bytes))).unwrap()
}
fn encoded(value: &serde_json::Value) -> Vec<u8> {
    rava_source::canonical::encode(value, 256 * 1024).unwrap()
}
fn fixture() -> (SourceStore, SourceOwnership, ResolvedSourceInputs) {
    fixture_named("Example")
}
#[path = "example_tests.rs"]
mod example_tests;
fn fixture_named(domain: &str) -> (SourceStore, SourceOwnership, ResolvedSourceInputs) {
    let text = format!("domain {domain}\r\n// á\r\ndef día() ret Int =\r\n  return 1\r\n");
    let mut store = SourceStore::default();
    let snapshot = store
        .add("example.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let source_digest = hash(text.as_bytes());
    let canonical_content = encoded(&json!({
        "schema":"rava.local-content", "version":1,
        "value": {
            "manifest": {
                "project":{"language":"0.0.1","unicode":"16.0.0","markdown":"commonmark-0.31.2-safe"},
                "package":null,"build":null,"native":null,"standard":[],"dependencies":[],
                "modules":[{"domain":domain,"path":"example.rava"}]
            },
            "files":[{"path":"example.rava","length":text.len(),"digest":source_digest}]
        }
    }));
    let instance = Instance::Local {
        local_content_digest: hash(&canonical_content),
        semantic_context: SemanticContext {
            language_profile: "0.1/M06-04-tasks".into(),
            standard_bundle_digest: None,
        },
        dependencies: vec![],
    };
    let identity = instance.digest().unwrap();
    let module = ModuleIdentity::Local {
        instance: identity.to_string(),
        domain: domain.into(),
    };
    let span = snapshot
        .span(text.find("def día").unwrap()..text.len())
        .unwrap();
    let source = SourceOwnership {
        snapshot,
        content_digest: source_digest.to_string(),
        module: module.clone(),
        declarations: vec![SourceDeclaration {
            key: SymbolKey {
                module: module.clone(),
                kind: SymbolKind::Function,
                name: vec!["día".into()],
            },
            kind: SymbolKind::Function,
            declaration_span: span,
        }],
    };
    let inputs = ResolvedSourceInputs {
        root: identity.clone(),
        instances: vec![(identity.clone(), instance)],
        modules: vec![ModuleId {
            owner: ModuleOwner::Local {
                instance: identity.clone(),
            },
            domain: domain.into(),
        }],
        contents: vec![InstanceContent::Local {
            instance: identity,
            canonical_content,
        }],
        source_modules: vec![AdmittedSourceModule {
            module,
            relative_path: "example.rava".into(),
            length: text.len(),
            source_digest,
        }],
    };
    (store, source, inputs)
}
fn equivalent(store: &mut SourceStore, source: &SourceOwnership) -> EquivalentSource {
    EquivalentSource {
        snapshot: store
            .add(
                "copied/example.rava",
                source.snapshot.text().as_bytes(),
                SourceLimit::default(),
            )
            .unwrap(),
        module: source.module.clone(),
        representative: SnapshotRef {
            file: source.snapshot.file(),
            revision: source.snapshot.revision(),
            content_digest: source.content_digest.clone(),
        },
    }
}
fn failure(source: SourceOwnership, inputs: ResolvedSourceInputs) -> Check {
    SourceOwnershipTable::new_resolved(vec![source], vec![], inputs)
        .unwrap_err()
        .1
        .check
}

#[test]
fn resolved_sources_require_the_content_bound_constructor() {
    let (_, source, inputs) = fixture();
    assert_eq!(
        SourceOwnershipTable::new(vec![source.clone()])
            .unwrap_err()
            .1
            .check,
        Check::InvalidSourceOwner
    );
    let key = source.declarations[0].key.clone();
    let table = SourceOwnershipTable::new_resolved(vec![source.clone()], vec![], inputs).unwrap();
    assert_eq!(
        table.owner(source.snapshot.file(), source.snapshot.revision()),
        Some(&source.module)
    );
    assert_eq!(
        table.declaration(&key).unwrap().declaration_span(),
        source.declarations[0].declaration_span
    );
}

#[test]
fn graph_and_content_are_revalidated_before_source_assertions() {
    let (_, source, inputs) = fixture();
    let mut wrong = inputs.clone();
    wrong.root = Digest::parse(&"0".repeat(64)).unwrap();
    assert_eq!(
        failure(source.clone(), wrong),
        Check::InvalidResolvedSourceGraph
    );
    let mut wrong = inputs.clone();
    wrong.instances[0].0 = Digest::parse(&"0".repeat(64)).unwrap();
    assert_eq!(
        failure(source.clone(), wrong),
        Check::InvalidResolvedSourceGraph
    );
    let mut wrong = inputs.clone();
    wrong.modules[0].owner = ModuleOwner::Published {
        instance: inputs.root.clone(),
    };
    assert_eq!(
        failure(source.clone(), wrong),
        Check::InvalidResolvedSourceGraph
    );
    for mutation in 0..4 {
        let mut wrong = inputs.clone();
        match mutation {
            0 => wrong.contents.clear(),
            1 => wrong.contents.push(clone_content(&wrong.contents[0])),
            2 => {
                let InstanceContent::Local {
                    canonical_content, ..
                } = &mut wrong.contents[0]
                else {
                    panic!()
                };
                canonical_content.push(b' ');
            }
            _ => wrong.modules[0].domain = "Other".into(),
        }
        assert_eq!(
            failure(source.clone(), wrong),
            Check::InvalidResolvedSourceContent,
            "{mutation}"
        );
    }
}

#[test]
fn source_mapping_requires_exact_path_length_digest_and_complete_inventory() {
    let (_, source, inputs) = fixture();
    for mutation in 0..6 {
        let mut wrong = inputs.clone();
        match mutation {
            0 => wrong.source_modules[0].relative_path = "other.rava".into(),
            1 => wrong.source_modules[0].length += 1,
            2 => wrong.source_modules[0].source_digest = Digest::parse(&"0".repeat(64)).unwrap(),
            3 => wrong.source_modules.clear(),
            4 => wrong.source_modules.push(wrong.source_modules[0].clone()),
            _ => {
                wrong.source_modules[0].module = ModuleIdentity::Local {
                    instance: inputs.root.to_string(),
                    domain: "Other".into(),
                }
            }
        }
        assert_eq!(
            failure(source.clone(), wrong),
            Check::InvalidResolvedSourceMapping,
            "{mutation}"
        );
    }
}

#[test]
fn changing_both_source_and_assertion_cannot_keep_the_old_instance() {
    let (mut store, mut source, mut inputs) = fixture();
    let text = source.snapshot.text().replace("return 1", "return 2");
    source.snapshot = store
        .add("replacement.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    source.content_digest = hash(text.as_bytes()).to_string();
    source.declarations[0].declaration_span = source
        .snapshot
        .span(text.find("def día").unwrap()..text.len())
        .unwrap();
    inputs.source_modules[0].source_digest = hash(text.as_bytes());
    inputs.source_modules[0].length = text.len();
    assert_eq!(failure(source, inputs), Check::InvalidResolvedSourceMapping);
}

#[test]
fn equivalent_unicode_sources_keep_one_declaration_and_both_original_revisions() {
    let (mut store, source, inputs) = fixture();
    let copy = equivalent(&mut store, &source);
    let copy_snapshot = copy.snapshot.clone();
    let key = source.declarations[0].key.clone();
    let table =
        SourceOwnershipTable::new_resolved(vec![source.clone()], vec![copy], inputs).unwrap();
    assert_eq!(table.source_count(), 2);
    assert_eq!(table.declaration_count(), 1);
    let canonical = table.declaration(&key).unwrap();
    let physical = table
        .declaration_at(&key, copy_snapshot.file(), copy_snapshot.revision())
        .unwrap();
    assert_eq!(canonical.snapshot().file(), source.snapshot.file());
    assert_eq!(physical.snapshot().file(), copy_snapshot.file());
    assert_eq!(
        physical.declaration_span().range(),
        canonical.declaration_span().range()
    );
    assert_eq!(
        physical
            .snapshot()
            .slice(physical.declaration_span())
            .unwrap(),
        canonical
            .snapshot()
            .slice(canonical.declaration_span())
            .unwrap()
    );
    assert_eq!(
        table.owner(copy_snapshot.file(), copy_snapshot.revision()),
        Some(&source.module)
    );
    let origin = SourceFunctionOrigin {
        declaration: key.clone(),
        type_arguments: vec![],
        derivation: SourceDerivation::Body,
        source: physical.snapshot_ref(),
        declaration_span: physical.declaration_span(),
    };
    assert!(
        table
            .verify_function_origin(&origin, physical.declaration_span(), &[], &[])
            .is_ok()
    );
    let revised = store
        .revise(
            copy_snapshot.file(),
            b"domain Example\n",
            SourceLimit::default(),
        )
        .unwrap();
    assert!(
        table
            .declaration_at(&key, revised.file(), revised.revision())
            .is_none()
    );
}

#[test]
fn equivalent_sources_reject_wrong_owner_bytes_revision_digest_and_chains() {
    let (mut store, source, inputs) = fixture();
    for mutation in 0..5 {
        let mut copy = equivalent(&mut store, &source);
        match mutation {
            0 => {
                copy.module = ModuleIdentity::Local {
                    instance: "0".repeat(64),
                    domain: "Example".into(),
                }
            }
            1 => {
                copy.snapshot = store
                    .add("changed.rava", b"different", SourceLimit::default())
                    .unwrap()
            }
            2 => copy.representative.content_digest = "0".repeat(64),
            3 => copy.representative.file = copy.snapshot.file(),
            _ => {
                let revision = store
                    .revise(
                        source.snapshot.file(),
                        source.snapshot.text().as_bytes(),
                        SourceLimit::default(),
                    )
                    .unwrap();
                copy.representative.revision = revision.revision();
            }
        }
        assert_eq!(
            SourceOwnershipTable::new_resolved(vec![source.clone()], vec![copy], inputs.clone())
                .unwrap_err()
                .1
                .check,
            Check::InvalidEquivalentSource,
            "{mutation}"
        );
    }
    let first = equivalent(&mut store, &source);
    let mut second = equivalent(&mut store, &source);
    second.representative.file = first.snapshot.file();
    second.representative.revision = first.snapshot.revision();
    assert_eq!(
        SourceOwnershipTable::new_resolved(
            vec![source.clone()],
            vec![first, second],
            inputs.clone()
        )
        .unwrap_err()
        .1
        .check,
        Check::InvalidEquivalentSource
    );
    let mut duplicate = equivalent(&mut store, &source);
    duplicate.snapshot = source.snapshot.clone();
    assert_eq!(
        SourceOwnershipTable::new_resolved(vec![source], vec![duplicate], inputs)
            .unwrap_err()
            .1
            .check,
        Check::DuplicateSourceOwnership
    );
}

#[test]
fn equivalents_share_exact_metadata_and_fact_allowances() {
    let (mut store, source, inputs) = fixture();
    let copies: Vec<_> = (0..3).map(|_| equivalent(&mut store, &source)).collect();
    let bytes =
        SourceOwnershipTable::new_resolved(vec![source.clone()], copies.clone(), inputs.clone())
            .unwrap()
            .metadata_bytes();
    assert!(
        SourceOwnershipTable::admit_resolved(
            vec![source.clone()],
            copies.clone(),
            inputs.clone(),
            5,
            bytes,
            resolved::PACKAGE_BYTES,
        )
        .is_ok()
    );
    let error = SourceOwnershipTable::admit_resolved(
        vec![source.clone()],
        copies.clone(),
        inputs.clone(),
        4,
        bytes,
        resolved::PACKAGE_BYTES,
    )
    .unwrap_err();
    assert_eq!(error.1.check, Check::SourceOwnershipBudgetExceeded);
    assert_eq!(
        error.1.budget,
        Some(("source ownership facts".into(), 4, 5))
    );
    let error = SourceOwnershipTable::admit_resolved(
        vec![source],
        copies,
        inputs,
        5,
        bytes - 1,
        resolved::PACKAGE_BYTES,
    )
    .unwrap_err();
    assert_eq!(error.1.check, Check::SourceOwnershipBudgetExceeded);
    assert_eq!(
        error.1.budget,
        Some(("source ownership metadata bytes".into(), bytes - 1, bytes))
    );
}

#[test]
fn local_source_cannot_gain_project_or_standard_owner_role() {
    let (_, source, inputs) = fixture();
    for module in [
        ModuleIdentity::Project {
            domain: "Example".into(),
        },
        ModuleIdentity::Standard {
            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
            domain: "Rava.String".into(),
        },
        ModuleIdentity::Published {
            instance: inputs.root.to_string(),
            domain: "Example".into(),
        },
    ] {
        let mut wrong = source.clone();
        wrong.module = module.clone();
        wrong.declarations[0].key.module = module.clone();
        let mut asserted = inputs.clone();
        asserted.source_modules[0].module = module;
        assert!(SourceOwnershipTable::new_resolved(vec![wrong], vec![], asserted).is_err());
    }
}

fn refresh_single_instance(source: &mut SourceOwnership, inputs: &mut ResolvedSourceInputs) {
    let InstanceContent::Local {
        instance,
        canonical_content,
    } = &mut inputs.contents[0]
    else {
        panic!()
    };
    let Instance::Local {
        local_content_digest,
        ..
    } = &mut inputs.instances[0].1
    else {
        panic!()
    };
    *local_content_digest = hash(canonical_content);
    let digest = inputs.instances[0].1.digest().unwrap();
    *instance = digest.clone();
    inputs.instances[0].0 = digest.clone();
    inputs.root = digest.clone();
    inputs.modules[0].owner = ModuleOwner::Local {
        instance: digest.clone(),
    };
    source.module = ModuleIdentity::Local {
        instance: digest.to_string(),
        domain: inputs.modules[0].domain.clone(),
    };
    source.declarations[0].key.module = source.module.clone();
    inputs.source_modules[0].module = source.module.clone();
}

#[test]
fn standard_sources_require_the_exact_compiled_bundle_path_and_bytes() {
    let (mut store, mut source, mut inputs) = fixture();
    let Instance::Local {
        semantic_context, ..
    } = &mut inputs.instances[0].1
    else {
        panic!()
    };
    semantic_context.standard_bundle_digest =
        Some(Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap());
    let InstanceContent::Local {
        canonical_content, ..
    } = &mut inputs.contents[0]
    else {
        panic!()
    };
    let mut value: serde_json::Value = serde_json::from_slice(canonical_content).unwrap();
    value["value"]["manifest"]["standard"] = json!(["Rava.String"]);
    *canonical_content = encoded(&value);
    refresh_single_instance(&mut source, &mut inputs);
    let payload = rava_stdlib::PAYLOAD_FILES
        .iter()
        .find(|file| file.path == "Rava/String.rava")
        .unwrap();
    let module = ModuleIdentity::Standard {
        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
        domain: "Rava.String".into(),
    };
    let standard = SourceOwnership {
        snapshot: store
            .add("String.rava", payload.bytes, SourceLimit::default())
            .unwrap(),
        content_digest: hash(payload.bytes).to_string(),
        module: module.clone(),
        declarations: vec![],
    };
    inputs.source_modules.push(AdmittedSourceModule {
        module,
        relative_path: payload.path.into(),
        length: payload.bytes.len(),
        source_digest: hash(payload.bytes),
    });
    assert!(
        SourceOwnershipTable::new_resolved(
            vec![source.clone(), standard.clone()],
            vec![],
            inputs.clone()
        )
        .is_ok()
    );
    for mutation in 0..3 {
        let mut wrong = inputs.clone();
        let mut row = standard.clone();
        match mutation {
            0 => wrong.source_modules[1].relative_path = "Rava/Codec.rava".into(),
            1 => {
                row.module = ModuleIdentity::Standard {
                    bundle_digest: "0".repeat(64),
                    domain: "Rava.String".into(),
                };
                wrong.source_modules[1].module = row.module.clone();
            }
            _ => {
                row.snapshot = store
                    .add(
                        "changed-String.rava",
                        b"domain Rava.String\n",
                        SourceLimit::default(),
                    )
                    .unwrap();
                row.content_digest = hash(row.snapshot.text().as_bytes()).to_string();
                wrong.source_modules[1].length = row.snapshot.text().len();
                wrong.source_modules[1].source_digest = hash(row.snapshot.text().as_bytes());
            }
        }
        assert_eq!(
            SourceOwnershipTable::new_resolved(vec![source.clone(), row], vec![], wrong)
                .unwrap_err()
                .1
                .check,
            Check::InvalidResolvedSourceMapping,
            "{mutation}"
        );
    }
}

fn chain(length: usize) -> (Vec<SourceOwnership>, ResolvedSourceInputs) {
    chain_domains(&vec!["Example"; length], false)
}
fn chain_domains(domains: &[&str], shortcut: bool) -> (Vec<SourceOwnership>, ResolvedSourceInputs) {
    let mut sources = Vec::new();
    let mut combined = None::<ResolvedSourceInputs>;
    let mut leaf = None;
    for (position, domain) in domains.iter().enumerate() {
        let (_, mut source, mut inputs) = fixture_named(domain);
        let InstanceContent::Local {
            canonical_content, ..
        } = &mut inputs.contents[0]
        else {
            panic!()
        };
        let mut manifest: serde_json::Value = serde_json::from_slice(canonical_content).unwrap();
        manifest["value"]["manifest"]["package"] =
            json!({"name":"example","version":"1.0.0","exports":[domain]});
        *canonical_content = encoded(&manifest);
        if let Some(previous) = &combined {
            let Instance::Local { dependencies, .. } = &mut inputs.instances[0].1 else {
                panic!()
            };
            dependencies.push(rava_source::package_identity::InstanceDependency {
                alias: rava_source::package_identity::Alias::parse("Next").unwrap(),
                instance: previous.root.clone(),
            });
            if shortcut && position > 1 {
                dependencies.insert(
                    0,
                    rava_source::package_identity::InstanceDependency {
                        alias: rava_source::package_identity::Alias::parse("Fast").unwrap(),
                        instance: leaf.clone().unwrap(),
                    },
                );
            }
            let bindings: Vec<_> = dependencies
                .iter()
                .map(|edge| json!({"alias":edge.alias,"kind":"local","instance":edge.instance}))
                .collect();
            let InstanceContent::Local {
                canonical_content, ..
            } = &mut inputs.contents[0]
            else {
                panic!()
            };
            let mut value: serde_json::Value = serde_json::from_slice(canonical_content).unwrap();
            value["value"]["manifest"]["dependencies"] = json!(bindings);
            *canonical_content = encoded(&value);
        }
        refresh_single_instance(&mut source, &mut inputs);
        sources.push(source);
        if let Some(combined) = &mut combined {
            combined.root = inputs.root;
            combined.instances.extend(inputs.instances);
            combined.modules.extend(inputs.modules);
            combined.contents.extend(inputs.contents);
            combined.source_modules.extend(inputs.source_modules);
        } else {
            leaf = Some(inputs.root.clone());
            combined = Some(inputs);
        }
    }
    let mut combined = combined.unwrap();
    combined.instances.sort_by(|a, b| a.0.cmp(&b.0));
    combined
        .modules
        .sort_by_cached_key(|module| encoded(&serde_json::to_value(module).unwrap()));
    combined.contents.sort_by(|a, b| {
        let InstanceContent::Local { instance: a, .. } = a else {
            panic!()
        };
        let InstanceContent::Local { instance: b, .. } = b else {
            panic!()
        };
        a.cmp(b)
    });
    (sources, combined)
}

#[test]
fn same_domain_declarations_in_distinct_instances_retain_separate_owners() {
    let (sources, inputs) = chain(2);
    let first = sources[0].declarations[0].key.clone();
    let second = sources[1].declarations[0].key.clone();
    let table = SourceOwnershipTable::new_resolved(sources, vec![], inputs).unwrap();
    assert_ne!(first.module, second.module);
    let a = table.declaration(&first).unwrap();
    let b = table.declaration(&second).unwrap();
    assert_ne!(a.owner(), b.owner());
    assert!(
        table
            .declaration_at(&first, b.snapshot().file(), b.snapshot().revision())
            .is_none()
    );
    assert!(
        table
            .declaration_at(&second, a.snapshot().file(), a.snapshot().revision())
            .is_none()
    );
    let wrong = SourceFunctionOrigin {
        declaration: first,
        type_arguments: vec![],
        derivation: SourceDerivation::Body,
        source: b.snapshot_ref(),
        declaration_span: b.declaration_span(),
    };
    assert_eq!(
        table
            .verify_function_origin(&wrong, b.declaration_span(), &[], &[])
            .unwrap_err()
            .1
            .check,
        Check::SourceFunctionDeclarationMismatch
    );
}

#[test]
fn resolved_constructor_applies_graph_depth_before_admitting_sources() {
    let (sources, inputs) = chain(64);
    assert!(SourceOwnershipTable::new_resolved(sources, vec![], inputs).is_ok());
    let (sources, inputs) = chain(65);
    assert_eq!(
        SourceOwnershipTable::new_resolved(sources, vec![], inputs)
            .unwrap_err()
            .1
            .check,
        Check::InvalidResolvedSourceGraph
    );
}

#[test]
fn canonical_module_lookup_handles_different_domains_and_shared_descendants() {
    let (sources, inputs) = chain_domains(&["Z", "A", "Middle", "A.B"], true);
    assert!(SourceOwnershipTable::new_resolved(sources, vec![], inputs).is_ok());
    for (length, accepted) in [(64, true), (65, false)] {
        let (sources, inputs) = chain_domains(&vec!["Example"; length], true);
        let result = SourceOwnershipTable::new_resolved(sources, vec![], inputs);
        if accepted {
            result.unwrap();
        } else {
            assert_eq!(
                result.unwrap_err().1.check,
                Check::InvalidResolvedSourceGraph
            );
        }
    }
}

#[test]
fn retained_capacity_is_charged_before_building_indexes() {
    let (_, mut source, inputs) = fixture();
    source.content_digest.reserve_exact(MAX_SCHEMA_BYTES);
    let error = SourceOwnershipTable::new_resolved(vec![source], vec![], inputs).unwrap_err();
    assert_eq!(error.1.check, Check::SourceOwnershipBudgetExceeded);
    assert_eq!(
        error.1.budget.as_ref().unwrap().0,
        "source ownership metadata bytes"
    );

    let (_, source, mut inputs) = fixture();
    let InstanceContent::Local {
        canonical_content, ..
    } = &mut inputs.contents[0]
    else {
        panic!()
    };
    canonical_content.reserve_exact(resolved::PACKAGE_BYTES);
    let error = SourceOwnershipTable::new_resolved(vec![source], vec![], inputs).unwrap_err();
    assert_eq!(error.1.check, Check::SourceOwnershipBudgetExceeded);
    assert_eq!(
        error.1.budget.as_ref().unwrap().0,
        "resolved source admission bytes"
    );
}

#[test]
fn resolved_content_rejects_changed_preimages_even_when_graph_hash_is_recomputed() {
    for mutation in 0..3 {
        let (_, mut source, mut inputs) = fixture();
        let InstanceContent::Local {
            canonical_content, ..
        } = &mut inputs.contents[0]
        else {
            panic!()
        };
        let mut value: serde_json::Value = serde_json::from_slice(canonical_content).unwrap();
        match mutation {
            0 => {
                value["value"]["manifest"]
                    .as_object_mut()
                    .unwrap()
                    .remove("build");
            }
            1 => {
                value["value"]["manifest"]
                    .as_object_mut()
                    .unwrap()
                    .remove("native");
            }
            _ => {
                value["value"]["manifest"]["dependencies"] =
                    json!([{"alias":"Next","kind":"local","instance":"0".repeat(64)}])
            }
        }
        *canonical_content = encoded(&value);
        refresh_single_instance(&mut source, &mut inputs);
        assert_eq!(
            failure(source, inputs),
            Check::InvalidResolvedSourceContent,
            "{mutation}"
        );
    }
}

#[test]
fn caller_allowance_reserves_the_complete_resolved_admission_peak() {
    fn admit(maximum: usize) -> Result<SourceOwnershipTable, VerificationError> {
        let (mut store, source, inputs) = fixture();
        let copy = equivalent(&mut store, &source);
        SourceOwnershipTable::new_resolved_with_metadata_limit(
            vec![source],
            vec![copy],
            inputs,
            maximum,
        )
    }
    let mut low = 0;
    let mut high = resolved::PACKAGE_BYTES;
    // Find the whole pipeline's boundary, including shared graph/content scratch.
    // Fresh inputs keep capacities identical for each admission attempt.
    admit(high).unwrap();
    while low < high {
        let middle = low + (high - low) / 2;
        if admit(middle).is_ok() {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    let exact = admit(low).unwrap();
    assert!(low > exact.metadata_bytes());
    assert!(low < resolved::PACKAGE_BYTES);
    assert!(admit(low - 1).is_err());
    assert_eq!(
        admit(usize::MAX).unwrap().metadata_bytes(),
        exact.metadata_bytes()
    );
    let error = admit(0).unwrap_err();
    assert_eq!(error.1.check, Check::SourceOwnershipBudgetExceeded);
    let (_, maximum, observed) = error.1.budget.unwrap();
    assert_eq!(maximum, 0);
    assert!(observed > 0);
}
