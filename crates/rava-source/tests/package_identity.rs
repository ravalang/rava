use rava_source::identity::{
    IdentityWireContext, InlineParameter, InlineType, ModuleIdentity, PublicTypeIdentity,
    SymbolKey, SymbolKind,
};
use rava_source::package_identity::{
    Alias, CheckedContentGraph, CheckedInstanceGraph, Digest, Instance, InstanceContent,
    InstanceDependency, ModuleId, ModuleOwner, SemanticContext,
};
use rava_source::package_identity::{PackageId, PackageKey, ReleaseId, SourceId, Version};
use sha2::{Digest as _, Sha256};

const LEAF: &[u8] = include_bytes!("../../../fixtures/package-metadata/leaf-content.json");
const PARENT: &[u8] = include_bytes!("../../../fixtures/package-metadata/parent-content.json");
const LEAF_INSTANCE: &[u8] =
    include_bytes!("../../../fixtures/package-metadata/leaf-instance.json");
const PARENT_INSTANCE: &[u8] =
    include_bytes!("../../../fixtures/package-metadata/parent-instance.json");
fn hash(bytes: &[u8]) -> Digest {
    Digest::parse(&format!("{:x}", Sha256::digest(bytes))).unwrap()
}
fn instance(bytes: &[u8]) -> Instance {
    serde_json::from_value(
        serde_json::from_slice::<serde_json::Value>(bytes).unwrap()["value"].clone(),
    )
    .unwrap()
}
type FixtureParts = (
    Digest,
    Vec<(Digest, Instance)>,
    Vec<ModuleId>,
    Vec<InstanceContent>,
);
fn fixture_parts() -> FixtureParts {
    let leaf = instance(LEAF_INSTANCE);
    let parent = instance(PARENT_INSTANCE);
    let root = parent.digest().unwrap();
    let child = leaf.digest().unwrap();
    let mut instances = vec![(root.clone(), parent), (child.clone(), leaf)];
    instances.sort_by(|a, b| a.0.cmp(&b.0));
    let modules = vec![
        ModuleId {
            owner: ModuleOwner::Local {
                instance: root.clone(),
            },
            domain: "Application".into(),
        },
        ModuleId {
            owner: ModuleOwner::Local {
                instance: child.clone(),
            },
            domain: "Values".into(),
        },
    ];
    let mut contents = vec![
        InstanceContent::Local {
            instance: root.clone(),
            canonical_content: PARENT.to_vec(),
        },
        InstanceContent::Local {
            instance: child,
            canonical_content: LEAF.to_vec(),
        },
    ];
    contents.sort_by(|a, b| a.instance().cmp(b.instance()));
    (root, instances, modules, contents)
}
#[test]
fn frozen_content_preimages_bind_exact_modules() {
    let (root, instances, modules, contents) = fixture_parts();
    assert_eq!(root, hash(PARENT_INSTANCE));
    for (digest, value) in &instances {
        assert_eq!(*digest, value.digest().unwrap());
    }
    let graph = CheckedInstanceGraph::admit(root, instances, modules).unwrap();
    let content = CheckedContentGraph::admit(&graph, contents).unwrap();
    let module = content.module(&graph.modules()[1]).unwrap();
    assert_eq!(module.path(), "src/café.rava");
    assert_eq!(module.length(), 56);
    assert_eq!(
        module.digest().as_str(),
        "6dcd68c075040eead7ab4f0c4b02917bdc6079f83982b33bbd47de75de9c9ef9"
    );
    assert_eq!(content.contents().len(), 2);
    assert!(content.metadata_bytes() >= LEAF.len() + PARENT.len());
}
#[test]
fn coupled_source_inventory_substitution_keeps_instance_bound() {
    let (root, instances, mut modules, mut contents) = fixture_parts();
    modules[1].domain = "Wrong".into();
    let graph = CheckedInstanceGraph::admit(root, instances, modules).unwrap();
    for content in &mut contents {
        if let InstanceContent::Local {
            canonical_content, ..
        } = content
        {
            *canonical_content = String::from_utf8(canonical_content.clone())
                .unwrap()
                .replace("Values", "Wrong")
                .into_bytes();
        }
    }
    assert!(
        CheckedContentGraph::admit(&graph, contents)
            .unwrap_err()
            .0
            .contains("content differs")
    );
}
#[test]
fn undeclared_module_and_wrong_owner_kind_reject() {
    let (root, instances, mut modules, contents) = fixture_parts();
    modules[1].domain = "Wrong".into();
    let graph = CheckedInstanceGraph::admit(root, instances, modules).unwrap();
    assert!(CheckedContentGraph::admit(&graph, contents).is_err());
    let (root, instances, mut modules, _) = fixture_parts();
    modules[0].owner = ModuleOwner::Published {
        instance: root.clone(),
    };
    assert!(CheckedInstanceGraph::admit(root, instances, modules).is_err());
}
#[test]
fn graph_digest_order_context_and_reachability_are_checked() {
    let (root, mut instances, modules, _) = fixture_parts();
    instances.reverse();
    assert!(CheckedInstanceGraph::admit(root, instances, modules).is_err());
    let (root, mut instances, modules, _) = fixture_parts();
    if let Instance::Local {
        semantic_context, ..
    } = &mut instances[0].1
    {
        semantic_context.language_profile = "other".into();
    }
    assert!(CheckedInstanceGraph::admit(root, instances, modules).is_err());
    let (root, mut instances, modules, _) = fixture_parts();
    instances[0].0 = hash(b"substitute");
    instances.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(CheckedInstanceGraph::admit(root, instances, modules).is_err());
}
fn chain(count: usize) -> (Digest, Vec<(Digest, Instance)>) {
    let mut instances = Vec::new();
    let mut child = None;
    for index in 0..count {
        let instance = Instance::Local {
            local_content_digest: hash(index.to_string().as_bytes()),
            semantic_context: SemanticContext {
                language_profile: "test".into(),
                standard_bundle_digest: None,
            },
            dependencies: child
                .iter()
                .map(|instance: &Digest| InstanceDependency {
                    alias: Alias::parse("Next").unwrap(),
                    instance: instance.clone(),
                })
                .collect(),
        };
        let digest = instance.digest().unwrap();
        child = Some(digest.clone());
        instances.push((digest, instance));
    }
    instances.sort_by(|a, b| a.0.cmp(&b.0));
    (child.unwrap(), instances)
}
#[test]
fn exact_depth_and_external_metadata_allowance() {
    let (root, instances) = chain(64);
    assert!(CheckedInstanceGraph::admit(root, instances, vec![]).is_ok());
    let (root, instances) = chain(65);
    assert!(
        CheckedInstanceGraph::admit(root, instances, vec![])
            .unwrap_err()
            .0
            .contains("depth")
    );
    let (root, instances, modules, _) = fixture_parts();
    let graph = CheckedInstanceGraph::admit(root, instances, modules).unwrap();
    let retained = graph.metadata_bytes();
    let (root, instances, modules, _) = fixture_parts();
    assert!(
        CheckedInstanceGraph::admit_with_metadata_limit(root, instances, modules, retained - 1)
            .is_err()
    );
    let (_, _, _, contents) = fixture_parts();
    assert!(
        CheckedContentGraph::admit_with_metadata_limit(
            &graph,
            contents,
            retained + LEAF.len() + PARENT.len()
        )
        .is_err()
    );
}
fn single_content(
    bytes: Vec<u8>,
) -> Result<CheckedContentGraph, rava_source::package_identity::InputError> {
    let Instance::Local {
        semantic_context, ..
    } = instance(LEAF_INSTANCE)
    else {
        unreachable!()
    };
    let instance = Instance::Local {
        local_content_digest: hash(&bytes),
        semantic_context,
        dependencies: vec![],
    };
    let owner = instance.digest().unwrap();
    let graph = CheckedInstanceGraph::admit(
        owner.clone(),
        vec![(owner.clone(), instance)],
        vec![ModuleId {
            owner: ModuleOwner::Local {
                instance: owner.clone(),
            },
            domain: "Values".into(),
        }],
    )
    .unwrap();
    CheckedContentGraph::admit(
        &graph,
        vec![InstanceContent::Local {
            instance: owner,
            canonical_content: bytes,
        }],
    )
}
#[test]
fn strict_content_shapes_reject_even_when_digest_is_recomputed() {
    let source = std::str::from_utf8(LEAF).unwrap();
    for malformed in [
        source.replace("\"native\":null,", ""),
        source.replace("\"build\":null", "\"build\":{}"),
        source.replace("\"length\":56", "\"length\":056"),
        source.replace("\\u00e9", "\\u00E9"),
        source.replace("\"domain\":\"Values\"", "\"domain\":\"Substitute\""),
    ] {
        assert!(single_content(malformed.into_bytes()).is_err());
    }
    let literal_del = source.replace("\\u00e9", "\u{7f}");
    assert!(single_content(literal_del.into_bytes()).is_ok());
    assert!(single_content(source.replace("\\u00e9", "\\u007f").into_bytes()).is_err());
}

#[test]
fn graph_wire_round_trip_has_flat_complete_instances_and_strict_shape() {
    let (root, instances, modules, _) = fixture_parts();
    let graph = CheckedInstanceGraph::admit(root, instances, modules.clone()).unwrap();
    let bytes = graph.wire_bytes(32 * 1024 * 1024).unwrap();
    assert_eq!(graph.wire_len(bytes.len()).unwrap(), bytes.len());
    assert!(graph.wire_bytes(bytes.len() - 1).is_err());
    let restored =
        CheckedInstanceGraph::read_wire(&bytes, modules.clone(), 32 * 1024 * 1024).unwrap();
    assert_eq!(restored.instances(), graph.instances());
    assert_eq!(restored.modules(), graph.modules());
    assert_eq!(restored.root(), graph.root());
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(value["instances"][0]["digest"].is_string());
    assert!(value["instances"][0]["kind"].is_string());
    value["instances"][0]["extra"] = true.into();
    let malformed = rava_source::canonical::encode(&value, 32 * 1024 * 1024).unwrap();
    assert!(CheckedInstanceGraph::read_wire(&malformed, modules, 32 * 1024 * 1024).is_err());
}

fn key(module: ModuleIdentity, kind: SymbolKind) -> SymbolKey {
    SymbolKey {
        module,
        kind,
        name: vec!["café".into(), "value".into()],
    }
}
#[test]
fn project_wire_bytes_preserve_the_existing_canonical_forms() {
    let context = IdentityWireContext::project_v1();
    for module in [
        ModuleIdentity::Project {
            domain: "Application".into(),
        },
        ModuleIdentity::Standalone { domain: None },
        ModuleIdentity::Standalone {
            domain: Some("Demo".into()),
        },
        ModuleIdentity::Core {
            catalog_digest: "a".repeat(64),
        },
        ModuleIdentity::Standard {
            bundle_digest: "b".repeat(64),
            domain: "Rava.String".into(),
        },
    ] {
        let legacy =
            rava_source::canonical::encode(&serde_json::to_value(&module).unwrap(), 32_768)
                .unwrap();
        assert_eq!(context.encode_module(&module, 32_768).unwrap(), legacy);
        assert_eq!(context.decode_module(&legacy, 32_768).unwrap(), module);
        let key = key(module, SymbolKind::Record);
        let legacy =
            rava_source::canonical::encode(&serde_json::to_value(&key).unwrap(), 32_768).unwrap();
        assert_eq!(context.encode_key(&key, 32_768).unwrap(), legacy);
        assert_eq!(context.decode_key(&legacy, 32_768).unwrap(), key);
        let ty = InlineType::Named {
            declaration: key,
            arguments: vec![],
            opaque: true,
        };
        let legacy =
            rava_source::canonical::encode(&serde_json::to_value(&ty).unwrap(), 32_768).unwrap();
        assert_eq!(context.encode_type(&ty, 32_768).unwrap(), legacy);
        assert_eq!(context.decode_type(&legacy, 32_768).unwrap(), ty);
    }
}
#[test]
fn selected_root_changes_wire_role_and_preserves_canonical_owner() {
    let (root, instances, modules, _) = fixture_parts();
    let graph = CheckedInstanceGraph::admit(root.clone(), instances, modules).unwrap();
    let context = IdentityWireContext::resolved_v2(Some(&graph)).unwrap();
    let ModuleOwner::Local { instance: child } = &graph.modules()[1].owner else {
        unreachable!()
    };
    let owner = ModuleIdentity::Local {
        instance: child.as_str().into(),
        domain: "Values".into(),
    };
    let encoded = context.encode_module(&owner, 32_768).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&encoded).unwrap()["origin"],
        "local"
    );
    assert_eq!(context.decode_module(&encoded, 32_768).unwrap(), owner);
    let selected = CheckedInstanceGraph::admit(
        child.clone(),
        vec![(
            child.clone(),
            graph.instance(child.as_str()).unwrap().clone(),
        )],
        vec![graph.modules()[1].clone()],
    )
    .unwrap();
    let selected_context = IdentityWireContext::resolved_v2(Some(&selected)).unwrap();
    let selected_bytes = selected_context.encode_module(&owner, 32_768).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&selected_bytes).unwrap()["origin"],
        "project"
    );
    assert_eq!(
        selected_context
            .decode_module(&selected_bytes, 32_768)
            .unwrap(),
        owner
    );
    assert!(context.decode_module(&selected_bytes, 32_768).is_err());
    assert!(selected_context.decode_module(&encoded, 32_768).is_err());
    assert!(
        IdentityWireContext::project_v1()
            .encode_module(&owner, 32_768)
            .is_err()
    );
    assert!(
        context
            .encode_module(
                &ModuleIdentity::Project {
                    domain: "Application".into()
                },
                32_768
            )
            .is_err()
    );
    assert!(
        context
            .encode_module(
                &ModuleIdentity::Local {
                    instance: root.as_str().into(),
                    domain: "Unknown".into()
                },
                32_768
            )
            .is_err()
    );
    assert!(
        context
            .encode_module(
                &ModuleIdentity::Published {
                    instance: root.as_str().into(),
                    domain: "Application".into()
                },
                32_768
            )
            .is_err()
    );
    assert!(
        context
            .encode_module(&ModuleIdentity::Standalone { domain: None }, 32_768)
            .is_err()
    );
    assert!(
        IdentityWireContext::resolved_v2(None)
            .unwrap()
            .decode_module(&encoded, 32_768)
            .is_err()
    );
}
#[test]
fn recursive_types_use_one_context_and_self_contained_resolved_identity() {
    let (root, instances, modules, _) = fixture_parts();
    let graph = CheckedInstanceGraph::admit(root.clone(), instances, modules).unwrap();
    let context = IdentityWireContext::resolved_v2(Some(&graph)).unwrap();
    let module = ModuleIdentity::Local {
        instance: root.as_str().into(),
        domain: "Application".into(),
    };
    let ty = InlineType::Function {
        parameters: vec![InlineParameter {
            label: "from".into(),
            ty: InlineType::Named {
                declaration: key(module.clone(), SymbolKind::Record),
                arguments: vec![InlineType::Parameter {
                    owner: key(module.clone(), SymbolKind::Function),
                    ordinal: 0,
                }],
                opaque: false,
            },
        }],
        result: Box::new(InlineType::Validated {
            value: Box::new(InlineType::Opaque { token: 7 }),
            rule: key(module, SymbolKind::Rule),
            fingerprint: "a".repeat(64),
        }),
        effects: vec!["Console".into(), "Network".into()],
    };
    let encoded = context.encode_type(&ty, 32_768).unwrap();
    assert_eq!(context.type_len(&ty, encoded.len()).unwrap(), encoded.len());
    assert!(context.encode_type(&ty, encoded.len() - 1).is_err());
    assert_eq!(context.decode_type(&encoded, 32_768).unwrap(), ty);
    assert!(context.decode_type(&encoded, encoded.len()).is_err());
    assert!(
        PublicTypeIdentity {
            snapshot: None,
            form: ty
        }
        .validate()
        .is_ok()
    );
}

#[test]
fn retained_content_ledger_contains_only_live_buffers() {
    use std::mem::size_of;
    let (root, instances, modules, contents) = fixture_parts();
    let graph = CheckedInstanceGraph::admit(root, instances, modules).unwrap();
    let expected_preimages = contents.iter().fold(
        size_of::<CheckedContentGraph>() + contents.capacity() * size_of::<InstanceContent>(),
        |bytes, content| {
            bytes
                + match content {
                    InstanceContent::Local {
                        instance,
                        canonical_content,
                    } => instance.storage_bytes() + canonical_content.capacity(),
                    _ => unreachable!(),
                }
        },
    );
    let content = CheckedContentGraph::admit(&graph, contents).unwrap();
    let expected_modules =
        content
            .modules()
            .iter()
            .fold(std::mem::size_of_val(content.modules()), |bytes, module| {
                let ModuleOwner::Local { instance } = &module.module().owner else {
                    unreachable!()
                };
                bytes
                    + instance.storage_bytes()
                    + module.module().domain.capacity()
                    + module.path().len()
                    + module.digest().storage_bytes()
            });
    assert_eq!(
        content.metadata_bytes(),
        expected_preimages + expected_modules
    );
}
fn insert_local(
    instances: &mut Vec<(Digest, Instance)>,
    label: &str,
    dependencies: Vec<InstanceDependency>,
) -> Digest {
    let instance = Instance::Local {
        local_content_digest: hash(label.as_bytes()),
        semantic_context: SemanticContext {
            language_profile: "test".into(),
            standard_bundle_digest: None,
        },
        dependencies,
    };
    let digest = instance.digest().unwrap();
    instances.push((digest.clone(), instance));
    digest
}
fn edges(children: &[Digest]) -> Vec<InstanceDependency> {
    children
        .iter()
        .enumerate()
        .map(|(index, instance)| InstanceDependency {
            alias: Alias::parse(&format!("Child{index:03}")).unwrap(),
            instance: instance.clone(),
        })
        .collect()
}
#[test]
fn final_instance_module_and_edge_limits_have_exact_boundaries() {
    for count in [256, 257] {
        let mut instances = Vec::new();
        let leaves: Vec<_> = (0..count - 65)
            .map(|index| insert_local(&mut instances, &format!("leaf{index}"), vec![]))
            .collect();
        let parents: Vec<_> = leaves
            .chunks(3)
            .enumerate()
            .map(|(index, children)| {
                insert_local(&mut instances, &format!("parent{index}"), edges(children))
            })
            .collect();
        let root = insert_local(&mut instances, "root", edges(&parents));
        assert_eq!(instances.len(), count);
        instances.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            CheckedInstanceGraph::admit(root, instances, vec![]).is_ok(),
            count == 256
        );
    }
    for count in [256, 257] {
        let (root, instances) = chain(1);
        let modules = (0..count)
            .map(|index| ModuleId {
                owner: ModuleOwner::Local {
                    instance: root.clone(),
                },
                domain: format!("Module{index:03}"),
            })
            .collect();
        assert_eq!(
            CheckedInstanceGraph::admit(root, instances, modules).is_ok(),
            count == 256
        );
    }
    for extra_edge in [false, true] {
        let mut instances = Vec::new();
        let mut leaves = Vec::new();
        for index in 0..64 {
            let dependencies = if extra_edge && index == 63 {
                edges(&leaves[..1])
            } else {
                vec![]
            };
            leaves.push(insert_local(
                &mut instances,
                &format!("leaf{index}"),
                dependencies,
            ));
        }
        let mut roots: Vec<_> = (0..63)
            .map(|index| insert_local(&mut instances, &format!("parent{index}"), edges(&leaves)))
            .collect();
        roots.push(leaves[0].clone());
        let root = insert_local(&mut instances, "root", edges(&roots));
        instances.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            instances
                .iter()
                .map(|(_, instance)| instance.dependencies().len())
                .sum::<usize>(),
            4096 + usize::from(extra_edge)
        );
        assert_eq!(
            CheckedInstanceGraph::admit(root, instances, vec![]).is_ok(),
            !extra_edge
        );
    }
}
#[test]
fn published_wire_retains_release_and_checks_kind() {
    let release = ReleaseId {
        package: PackageId {
            source_id: SourceId::parse(&format!("source:{}", "a".repeat(32))).unwrap(),
            package_key: PackageKey::parse(&format!("package:{}", "b".repeat(32))).unwrap(),
        },
        version: Version::parse("1.2.3-preview.4").unwrap(),
        content_digest: hash(b"payload"),
    };
    let child = Instance::Published {
        release,
        semantic_context: SemanticContext {
            language_profile: "test".into(),
            standard_bundle_digest: None,
        },
        dependencies: vec![],
    };
    let child_digest = child.digest().unwrap();
    let mut instances = vec![(child_digest.clone(), child)];
    let root = insert_local(
        &mut instances,
        "root",
        edges(std::slice::from_ref(&child_digest)),
    );
    instances.sort_by(|a, b| a.0.cmp(&b.0));
    let module = ModuleId {
        owner: ModuleOwner::Published {
            instance: child_digest.clone(),
        },
        domain: "Library".into(),
    };
    let graph = CheckedInstanceGraph::admit(root, instances, vec![module.clone()]).unwrap();
    let bytes = graph.wire_bytes(65_536).unwrap();
    let restored = CheckedInstanceGraph::read_wire(&bytes, vec![module], 65_536).unwrap();
    assert_eq!(restored.instances(), graph.instances());
    let owner = ModuleIdentity::Published {
        instance: child_digest.as_str().into(),
        domain: "Library".into(),
    };
    let context = IdentityWireContext::resolved_v2(Some(&graph)).unwrap();
    let encoded = context.encode_module(&owner, 32_768).unwrap();
    assert_eq!(context.decode_module(&encoded, 32_768).unwrap(), owner);
    assert_source_keys(context, &owner);
    assert!(
        context
            .encode_module(
                &ModuleIdentity::Local {
                    instance: child_digest.as_str().into(),
                    domain: "Library".into()
                },
                32_768
            )
            .is_err()
    );
}

fn assert_source_key(
    context: IdentityWireContext<'_>,
    module: &ModuleIdentity,
    path: Option<&str>,
) {
    // This is the export's pre-change encoder: materialize the public module,
    // then hash canonical {module,path} bytes, including their final LF.
    let old_module: serde_json::Value =
        serde_json::from_slice(&context.encode_module(module, 32_768).unwrap()).unwrap();
    let old_preimage = rava_source::canonical::encode(
        &serde_json::json!({"module": old_module, "path": path}),
        32_768,
    )
    .unwrap();
    let key = context
        .source_key(module, path, old_preimage.len())
        .unwrap();
    assert_eq!(key.as_slice(), hash(&old_preimage).as_str().as_bytes());
    assert_eq!(
        context.source_key(module, path, old_preimage.len() - 1),
        Err(rava_source::identity::IdentityError::Limit)
    );
}

fn assert_source_keys(context: IdentityWireContext<'_>, module: &ModuleIdentity) {
    assert_source_key(context, module, None);
    if !matches!(module, ModuleIdentity::Standalone { .. }) {
        for path in [
            "src/main.rava",
            "src/café 😀.rava",
            "src/quote\"tab\tline\r\n.rava",
            "src/a\u{8}\u{c}\u{1f}.rava",
        ] {
            assert_source_key(context, module, Some(path));
        }
    }
}

#[test]
fn source_keys_preserve_prior_encoder_for_each_owner_and_profile() {
    for context in [
        IdentityWireContext::project_v1(),
        IdentityWireContext::resolved_v2(None).unwrap(),
    ] {
        for module in [
            ModuleIdentity::Standalone { domain: None },
            ModuleIdentity::Standalone {
                domain: Some("Documentation".into()),
            },
            ModuleIdentity::Core {
                catalog_digest: "a".repeat(64),
            },
            ModuleIdentity::Standard {
                bundle_digest: "b".repeat(64),
                domain: "Rava.String".into(),
            },
        ] {
            assert_source_keys(context, &module);
        }
    }
    assert_source_keys(
        IdentityWireContext::project_v1(),
        &ModuleIdentity::Project {
            domain: "Application".into(),
        },
    );
    let (root, instances, modules, _) = fixture_parts();
    let graph = CheckedInstanceGraph::admit(root, instances, modules).unwrap();
    let context = IdentityWireContext::resolved_v2(Some(&graph)).unwrap();
    for module in graph.modules() {
        let ModuleOwner::Local { instance } = &module.owner else {
            unreachable!()
        };
        assert_source_keys(
            context,
            &ModuleIdentity::Local {
                instance: instance.as_str().into(),
                domain: module.domain.clone(),
            },
        );
    }
    // The published-owner fixture above exercises the remaining owner kind.
}

#[test]
fn source_keys_match_pinned_prechange_bytes() {
    let context = IdentityWireContext::project_v1();
    for (module, path, expected) in [
        (
            ModuleIdentity::Project {
                domain: "Application".into(),
            },
            Some("src/main.rava"),
            "0e976e2de43e492a20e596601ece520565384c66b0c9f90798d2206e7e677ef5",
        ),
        (
            ModuleIdentity::Standalone { domain: None },
            None,
            "9cc9cef0cb0c062a127652a955034c436f6e7585126af0a1270b7fe2d00ea762",
        ),
        (
            ModuleIdentity::Standard {
                bundle_digest: "b".repeat(64),
                domain: "Rava.String".into(),
            },
            Some("string.rava"),
            "c4a12cc7a068338a64306031e4668e0554d36c256d2c6d26c83d4a232899e656",
        ),
    ] {
        assert_eq!(
            context
                .source_key(&module, path, 32_768)
                .unwrap()
                .as_slice(),
            expected.as_bytes()
        );
    }
}

#[test]
fn source_keys_keep_portable_paths_and_checked_membership() {
    let context = IdentityWireContext::project_v1();
    let module = ModuleIdentity::Project {
        domain: "Application".into(),
    };
    for path in [
        "",
        "/a.rava",
        "./a.rava",
        "../a.rava",
        "a//b",
        "a/./b",
        "a/../b",
        "a\\b",
        "a\0b",
        "a/",
    ] {
        assert_eq!(
            context.source_key(&module, Some(path), 32_768),
            Err(rava_source::identity::IdentityError::Name)
        );
    }
    assert_eq!(
        context.source_key(
            &ModuleIdentity::Standalone { domain: None },
            Some("a.rava"),
            32_768,
        ),
        Err(rava_source::identity::IdentityError::Name)
    );
    let (root, instances, modules, _) = fixture_parts();
    let graph = CheckedInstanceGraph::admit(root.clone(), instances, modules).unwrap();
    let resolved = IdentityWireContext::resolved_v2(Some(&graph)).unwrap();
    for owner in [
        module,
        ModuleIdentity::Local {
            instance: root.as_str().into(),
            domain: "Undeclared".into(),
        },
        ModuleIdentity::Published {
            instance: root.as_str().into(),
            domain: "Application".into(),
        },
        ModuleIdentity::Standalone { domain: None },
    ] {
        assert!(resolved.source_key(&owner, None, 32_768).is_err());
    }
    assert!(
        context
            .source_key(
                &ModuleIdentity::Local {
                    instance: root.as_str().into(),
                    domain: "Application".into(),
                },
                None,
                32_768,
            )
            .is_err()
    );
}
