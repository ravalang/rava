use super::*;
use rava_source::{
    SourceLimit, SourceStore, canonical,
    package_identity::{
        Alias, CheckedInstanceGraph, CompleteContentGraph, Digest, Instance, InstanceDependency,
        ModuleId, ModuleOwner, SemanticContext,
    },
};
use serde_json::{Value, json};
use sha2::Digest as _;

const MAX: usize = 32 * 1024 * 1024;
fn hash(bytes: &[u8]) -> Digest {
    Digest::parse(&format!("{:x}", Sha256::digest(bytes))).unwrap()
}
fn bytes(value: &Value) -> Vec<u8> {
    canonical::encode(value, MAX).unwrap()
}
fn text(domain: &str, value: usize) -> String {
    format!(
        "domain {domain}\r\n// á\r\ntype Item has\r\n  value of Int\r\ntype Choice is\r\n  or Ready\r\ndef día() ret Int =\r\n  return {value}\r\n"
    )
}
fn document(domain: &str, alternatives: bool, standard: bool, child: Option<&Digest>) -> Value {
    let main = text(domain, 1);
    let other = text(domain, 2);
    let empty = format!("domain {domain}.Empty\r\n");
    let mut files =
        vec![json!({"path":"a.rava","length":main.len(),"digest":hash(main.as_bytes())})];
    if alternatives {
        files.push(json!({"path":"b.rava","length":other.len(),"digest":hash(other.as_bytes())}));
    }
    files.push(json!({"path":"empty.rava","length":empty.len(),"digest":hash(empty.as_bytes())}));
    json!({"schema":"rava.local-content","version":1,"value":{
        "files":files,
        "manifest":{
            "project":{"language":"0.0.1","unicode":"16.0.0","markdown":"commonmark-0.31.2-safe"},
            "package": if domain == "Library" { json!({"name":"helper","version":"1.0.0","exports":["Library","Library.Empty"]}) } else { Value::Null },
            "build": if alternatives { json!({"schema":1,"features":[],"configurations":[
                {"name":"first","target":"aarch64-apple-darwin","profile":"development","features":[]},
                {"name":"second","target":"aarch64-unknown-linux-gnu","profile":"release","features":[]}],
                "modules":[{"domain":domain,"alternatives":[{"configuration":"first","path":"a.rava"},{"configuration":"second","path":"b.rava"}]}]}) } else { Value::Null },
            "native":null,
            "standard":if standard { json!(["Rava.String"]) } else { json!([]) },
            "dependencies": child.map_or(json!([]), |id| json!([{"alias":"Helper","instance":id,"kind":"local"}])),
            "modules":[{"domain":domain,"path":"a.rava"},{"domain":format!("{domain}.Empty"),"path":"empty.rava"}]
        }
    }})
}
fn instance(value: &Value, standard: bool, child: Option<&Digest>) -> Instance {
    Instance::Local {
        local_content_digest: hash(&bytes(value)),
        semantic_context: SemanticContext {
            language_profile: "0.1/M06-04-tasks".into(),
            standard_bundle_digest: standard
                .then(|| Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap()),
        },
        dependencies: child.map_or_else(Vec::new, |id| {
            vec![InstanceDependency {
                alias: Alias::parse("Helper").unwrap(),
                instance: id.clone(),
            }]
        }),
    }
}
fn source(store: &mut SourceStore, owner: &Digest, domain: &str, value: usize) -> SourceOwnership {
    let text = if value == 0 {
        format!("domain {domain}\r\n")
    } else {
        text(domain, value)
    };
    let snapshot = store
        .add(
            format!("{domain}-{value}.rava"),
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let module = ModuleIdentity::Local {
        instance: owner.to_string(),
        domain: domain.into(),
    };
    let declarations = if value == 0 {
        vec![]
    } else {
        [
            (SymbolKind::Record, vec!["Item"], "type Item"),
            (SymbolKind::Field, vec!["Item", "value"], "value of Int"),
            (SymbolKind::Variant, vec!["Choice"], "type Choice"),
            (SymbolKind::Case, vec!["Choice", "Ready"], "or Ready"),
            (SymbolKind::Function, vec!["día"], "def día"),
        ]
        .into_iter()
        .map(|(kind, name, needle)| {
            let start = text.find(needle).unwrap();
            SourceDeclaration {
                key: SymbolKey {
                    module: module.clone(),
                    kind,
                    name: name.into_iter().map(str::to_owned).collect(),
                },
                kind,
                declaration_span: snapshot.span(start..start + needle.len()).unwrap(),
            }
        })
        .collect()
    };
    SourceOwnership {
        snapshot,
        content_digest: hash(text.as_bytes()).to_string(),
        module,
        declarations,
    }
}
struct Fixture {
    graph: CompleteContentGraph,
    root: Digest,
    local: Vec<SourceOwnership>,
    second: Vec<SourceOwnership>,
    child_first: SourceOwnershipTable,
    child_second: SourceOwnershipTable,
    store: SourceStore,
}
fn fixture(alternatives: bool, standard: bool) -> Fixture {
    let child_doc = document("Library", true, standard, None);
    let child_instance = instance(&child_doc, standard, None);
    let child = child_instance.digest().unwrap();
    let root_doc = document("Application", alternatives, standard, Some(&child));
    let root_instance = instance(&root_doc, standard, Some(&child));
    let root = root_instance.digest().unwrap();
    let mut modules = vec![];
    for (id, domain) in [(&root, "Application"), (&child, "Library")] {
        for domain in [domain.to_owned(), format!("{domain}.Empty")] {
            modules.push(ModuleId {
                owner: ModuleOwner::Local {
                    instance: id.clone(),
                },
                domain,
            });
        }
    }
    modules.sort_by_cached_key(|value| {
        canonical::encode(&serde_json::to_value(value).unwrap(), MAX).unwrap()
    });
    let mut instances = vec![
        (root.clone(), root_instance),
        (child.clone(), child_instance),
    ];
    instances.sort_by(|a, b| a.0.cmp(&b.0));
    let graph = CheckedInstanceGraph::admit(root.clone(), instances, modules).unwrap();
    let mut contents = vec![
        InstanceContent::Local {
            instance: root.clone(),
            canonical_content: bytes(&root_doc),
        },
        InstanceContent::Local {
            instance: child.clone(),
            canonical_content: bytes(&child_doc),
        },
    ];
    contents.sort_by(|a, b| a.instance().cmp(b.instance()));
    let graph = CompleteContentGraph::admit_with_metadata_limit(&graph, contents, MAX).unwrap();
    let mut store = SourceStore::default();
    let local = vec![
        source(&mut store, &root, "Application", 1),
        source(&mut store, &root, "Application.Empty", 0),
    ];
    let second = vec![
        source(&mut store, &root, "Application", 2),
        local[1].clone(),
    ];
    let child_first = vec![
        source(&mut store, &child, "Library", 1),
        source(&mut store, &child, "Library.Empty", 0),
    ];
    let child_second = vec![
        source(&mut store, &child, "Library", 2),
        child_first[1].clone(),
    ];
    let first = graph.source_row(&child, Some("first"), MAX).unwrap();
    let child_first =
        SourceOwnershipTable::new_row_with_metadata_limit(child_first, vec![], &first, &[], MAX)
            .unwrap()
            .into_table();
    let second_row = graph.source_row(&child, Some("second"), MAX).unwrap();
    let child_second = SourceOwnershipTable::new_row_with_metadata_limit(
        child_second,
        vec![],
        &second_row,
        &[],
        MAX,
    )
    .unwrap()
    .into_table();
    Fixture {
        graph,
        root,
        local,
        second,
        child_first,
        child_second,
        store,
    }
}
fn imported(f: &Fixture) -> Vec<CheckedSourceModule<'_>> {
    let mut views: Vec<_> = f
        .child_first
        .sources
        .iter()
        .map(|s| f.child_first.module(&s.module).unwrap())
        .collect();
    views.sort_by(|a, b| a.owner().cmp(b.owner()));
    views
}
fn local_copy(values: &[SourceOwnership], spare: usize) -> Vec<SourceOwnership> {
    let mut result = Vec::with_capacity(values.len() + spare);
    result.extend_from_slice(values);
    for source in &mut result {
        source.content_digest.reserve_exact(spare);
        source.declarations.reserve_exact(spare);
        for declaration in &mut source.declarations {
            declaration.key.name.reserve_exact(spare);
            for name in &mut declaration.key.name {
                name.reserve_exact(spare);
            }
        }
    }
    result
}

#[test]
fn fixed_and_alternative_rows_keep_original_fields_cases_and_empty_modules() {
    for alternative in [false, true] {
        let f = fixture(alternative, false);
        for (name, sources) in if alternative {
            vec![(Some("first"), &f.local), (Some("second"), &f.second)]
        } else {
            vec![(None, &f.local)]
        } {
            let row = f.graph.source_row(&f.root, name, MAX).unwrap();
            let owned = SourceOwnershipTable::new_row_with_metadata_limit(
                sources.clone(),
                vec![],
                &row,
                &imported(&f),
                MAX,
            )
            .unwrap();
            assert_eq!(owned.table().sources.len(), 4);
            for source in sources {
                let module = owned.table().module(&source.module).unwrap();
                assert!(std::ptr::eq(module.snapshot(), source.snapshot.as_ref()));
                assert_eq!(module.content_digest(), source.content_digest);
                assert_eq!(module.declarations().len(), source.declarations.len());
                for (view, original) in module.declarations().zip(&source.declarations) {
                    assert_eq!(view.key(), &original.key);
                    assert_eq!(view.declaration_span(), original.declaration_span);
                }
            }
            let first = f
                .child_first
                .sources
                .iter()
                .find(|s| !s.declarations.is_empty())
                .unwrap();
            assert!(std::ptr::eq(
                owned.table().module(&first.module).unwrap().snapshot(),
                first.snapshot.as_ref()
            ));
            assert_ne!(
                f.child_second
                    .module(&first.module)
                    .unwrap()
                    .snapshot()
                    .file(),
                first.snapshot.file()
            );
            assert!(
                f.child_second
                    .module(&first.module)
                    .unwrap()
                    .snapshot()
                    .text()
                    .contains("return 2")
            );
        }
    }
}

#[test]
fn local_coverage_owner_digest_and_original_ranges_are_required() {
    let f = fixture(true, false);
    let row = f.graph.source_row(&f.root, Some("first"), MAX).unwrap();
    for mutation in 0..7 {
        let mut local = f.local.clone();
        match mutation {
            0 => {
                local.pop();
            }
            1 => local.push(local[0].clone()),
            2 => local[0] = f.second[0].clone(),
            3 => {
                local[0].module = ModuleIdentity::Local {
                    instance: "0".repeat(64),
                    domain: "Application".into(),
                }
            }
            4 => local[0].content_digest = "0".repeat(64),
            5 => local[0].declarations[0].declaration_span = local[0].snapshot.span(0..0).unwrap(),
            6 => local[0].declarations[0].key.module = local[1].module.clone(),
            _ => unreachable!(),
        }
        assert!(
            SourceOwnershipTable::new_row_with_metadata_limit(local, vec![], &row, &[], MAX)
                .is_err(),
            "{mutation}"
        );
    }
}

#[test]
fn imported_views_are_unique_ordered_and_bound_to_complete_content() {
    let f = fixture(false, false);
    let row = f.graph.source_row(&f.root, None, MAX).unwrap();
    let views = imported(&f);
    let own =
        SourceOwnershipTable::new_row_with_metadata_limit(f.local.clone(), vec![], &row, &[], MAX)
            .unwrap();
    let mut altered = f.child_first.sources[0].clone();
    // An admitted standalone table has a valid physical row but no captured local authority.
    altered.module = ModuleIdentity::Standalone {
        domain: Some("Foreign".into()),
    };
    for d in &mut altered.declarations {
        d.key.module = altered.module.clone();
    }
    let foreign = SourceOwnershipTable::new(vec![altered]).unwrap();
    for bad in [
        vec![views[0], views[0]],
        vec![views[1], views[0]],
        vec![own.table().module(&f.local[0].module).unwrap()],
        vec![foreign.module(&foreign.sources[0].module).unwrap()],
    ] {
        assert!(
            SourceOwnershipTable::new_row_with_metadata_limit(
                f.local.clone(),
                vec![],
                &row,
                &bad,
                MAX
            )
            .is_err()
        );
    }
    let other = fixture(false, true);
    let other_views = imported(&other);
    assert!(
        SourceOwnershipTable::new_row_with_metadata_limit(
            f.local.clone(),
            vec![],
            &row,
            &other_views,
            MAX
        )
        .is_err()
    );
}

#[test]
fn standard_views_require_the_compiled_bundle_context_and_bytes() {
    let mut f = fixture(false, true);
    let row = f.graph.source_row(&f.root, None, MAX).unwrap();
    let payload = rava_stdlib::PAYLOAD_FILES
        .iter()
        .find(|v| v.path == "Rava/String.rava")
        .unwrap();
    let module = ModuleIdentity::Standard {
        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
        domain: "Rava.String".into(),
    };
    let standard = SourceOwnership {
        snapshot: f
            .store
            .add("std.rava", payload.bytes, SourceLimit::default())
            .unwrap(),
        content_digest: hash(payload.bytes).to_string(),
        module: module.clone(),
        declarations: vec![],
    };
    let standard_table = SourceOwnershipTable::new(vec![standard.clone()]).unwrap();
    let view = standard_table.module(&module).unwrap();
    assert!(
        SourceOwnershipTable::new_row_with_metadata_limit(
            f.local.clone(),
            vec![],
            &row,
            &[view],
            MAX
        )
        .is_ok()
    );
    let absent = fixture(false, false);
    let absent_row = absent.graph.source_row(&absent.root, None, MAX).unwrap();
    assert!(
        SourceOwnershipTable::new_row_with_metadata_limit(
            absent.local.clone(),
            vec![],
            &absent_row,
            &[view],
            MAX
        )
        .is_err()
    );
    for changed_bundle in [false, true] {
        let mut changed = standard.clone();
        if changed_bundle {
            changed.module = ModuleIdentity::Standard {
                bundle_digest: "0".repeat(64),
                domain: "Rava.String".into(),
            };
        } else {
            changed.snapshot = f
                .store
                .add(
                    "modified.rava",
                    b"domain Rava.String\n",
                    SourceLimit::default(),
                )
                .unwrap();
            changed.content_digest = hash(changed.snapshot.text().as_bytes()).to_string();
        }
        let table = SourceOwnershipTable::new(vec![changed]).unwrap();
        assert!(
            SourceOwnershipTable::new_row_with_metadata_limit(
                f.local.clone(),
                vec![],
                &row,
                &[table.module(&table.sources[0].module).unwrap()],
                MAX
            )
            .is_err()
        );
    }
}

#[test]
fn physical_equivalents_keep_their_own_coordinates() {
    let mut f = fixture(false, false);
    let snapshot = f
        .store
        .add(
            "copy.rava",
            f.local[0].snapshot.text().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let equivalent = EquivalentSource {
        snapshot: snapshot.clone(),
        module: f.local[0].module.clone(),
        representative: SnapshotRef {
            file: f.local[0].snapshot.file(),
            revision: f.local[0].snapshot.revision(),
            content_digest: f.local[0].content_digest.clone(),
        },
    };
    let row = f.graph.source_row(&f.root, None, MAX).unwrap();
    let table = SourceOwnershipTable::new_row_with_metadata_limit(
        f.local.clone(),
        vec![equivalent.clone()],
        &row,
        &imported(&f),
        MAX,
    )
    .unwrap();
    let declaration = table
        .table()
        .declaration_at(
            &f.local[0].declarations[1].key,
            snapshot.file(),
            snapshot.revision(),
        )
        .unwrap();
    assert_eq!(declaration.snapshot().file(), snapshot.file());
    assert_eq!(
        declaration.declaration_span().range(),
        f.local[0].declarations[1].declaration_span.range()
    );
    let mut bad = equivalent;
    bad.representative.content_digest = "0".repeat(64);
    assert!(
        SourceOwnershipTable::new_row_with_metadata_limit(
            f.local.clone(),
            vec![bad],
            &row,
            &[],
            MAX
        )
        .is_err()
    );
}

#[test]
fn exact_peak_and_spare_capacity_include_earlier_import_copies() {
    let f = fixture(false, false);
    let row = f.graph.source_row(&f.root, None, MAX).unwrap();
    let views = imported(&f);
    for spare in [0, 19] {
        let first = SourceOwnershipTable::new_row_with_metadata_limit(
            local_copy(&f.local, spare),
            vec![],
            &row,
            &views,
            MAX,
        )
        .unwrap();
        let peak = first.peak_metadata_bytes();
        let retained = first.metadata_bytes();
        assert!(peak > retained);
        assert_eq!(retained, first.table().metadata_bytes() + WRAPPER);
        let measured = preflight(
            &first.table.sources,
            &first.table.equivalents,
            (
                first.table.sources.capacity(),
                first.table.equivalents.capacity(),
            ),
            MAX_SEMANTIC_FACTS,
            MAX,
            true,
        )
        .unwrap()
            - first.table.sources.len() * size_of::<usize>()
            + WRAPPER;
        assert_eq!(retained, measured);
        for _ in 0..3 {
            let exact = SourceOwnershipTable::new_row_with_metadata_limit(
                local_copy(&f.local, spare),
                vec![],
                &row,
                &views,
                peak,
            )
            .unwrap();
            assert_eq!(exact.peak_metadata_bytes(), peak);
            assert_eq!(exact.metadata_bytes(), retained);
            assert_eq!(
                SourceOwnershipTable::new_row_with_metadata_limit(
                    local_copy(&f.local, spare),
                    vec![],
                    &row,
                    &views,
                    peak - 1
                )
                .unwrap_err()
                .1
                .check,
                V::SourceOwnershipBudgetExceeded
            );
        }
        assert_eq!(f.child_first.sources.len(), 2);
        assert_eq!(f.child_second.sources.len(), 2);
    }
}

#[test]
fn local_and_combined_module_limits_report_their_exact_bounds() {
    let f = fixture(false, false);
    let row = f.graph.source_row(&f.root, None, MAX).unwrap();
    let failure = SourceOwnershipTable::new_row_with_metadata_limit(
        vec![f.local[0].clone(); 257],
        vec![],
        &row,
        &[],
        MAX,
    )
    .unwrap_err();
    assert_eq!(
        failure
            .1
            .budget
            .as_ref()
            .map(|(_, maximum, observed)| (*maximum, *observed)),
        Some((256, 257))
    );
    let views = imported(&f);
    let failure = SourceOwnershipTable::new_row_with_metadata_limit(
        f.local.clone(),
        vec![],
        &row,
        &vec![views[0]; 319],
        MAX,
    )
    .unwrap_err();
    assert_eq!(
        failure
            .1
            .budget
            .as_ref()
            .map(|(_, maximum, observed)| (*maximum, *observed)),
        Some((320, 321))
    );
}

#[test]
fn dependency_alternatives_preserve_separate_admitted_originals() {
    let f = fixture(false, false);
    let row = f.graph.source_row(&f.root, None, MAX).unwrap();
    let owner = &f.child_first.sources[0].module;
    let first = f.child_first.module(owner).unwrap();
    let second = f.child_second.module(owner).unwrap();
    assert_ne!(first.content_digest(), second.content_digest());
    for view in [first, second] {
        let retained = SourceOwnershipTable::new_row_with_metadata_limit(
            f.local.clone(),
            vec![],
            &row,
            &[view],
            MAX,
        )
        .unwrap();
        let imported = retained.table().module(owner).unwrap();
        assert!(std::ptr::eq(imported.snapshot(), view.snapshot()));
        assert_eq!(imported.content_digest(), view.content_digest());
    }
    assert!(
        SourceOwnershipTable::new_row_with_metadata_limit(
            f.local.clone(),
            vec![],
            &row,
            &[first, second],
            MAX,
        )
        .is_err()
    );
    assert!(
        f.child_first
            .module(owner)
            .unwrap()
            .snapshot()
            .text()
            .contains("return 1")
    );
    assert!(
        f.child_second
            .module(owner)
            .unwrap()
            .snapshot()
            .text()
            .contains("return 2")
    );
}

#[test]
fn row_workspace_is_included_in_nested_metadata_limit_observations() {
    let f = fixture(false, false);
    let row = f.graph.source_row(&f.root, None, MAX).unwrap();
    let first =
        SourceOwnershipTable::new_row_with_metadata_limit(f.local.clone(), vec![], &row, &[], MAX)
            .unwrap();
    let peak = first.peak_metadata_bytes();
    drop(first);
    SourceOwnershipTable::new_row_with_metadata_limit(f.local.clone(), vec![], &row, &[], peak)
        .unwrap();
    for maximum in [WORKSPACE + WRAPPER + 1, peak - 1] {
        let failure = SourceOwnershipTable::new_row_with_metadata_limit(
            f.local.clone(),
            vec![],
            &row,
            &[],
            maximum,
        )
        .unwrap_err();
        let (resource, reported, observed) = failure.1.budget.as_ref().unwrap();
        assert_eq!(resource, "source ownership metadata bytes");
        assert_eq!(*reported, maximum);
        assert!(*observed > maximum);
    }
    let count = budget("row source modules", 320, 321);
    assert_eq!(
        include_workspace(count.clone(), WORKSPACE).1.budget,
        count.1.budget
    );
    let identity = budget("source owner identity bytes", 16_384, 16_385);
    assert_eq!(
        include_workspace(identity.clone(), WORKSPACE).1.budget,
        identity.1.budget
    );
}

#[path = "row_tests/metered.rs"]
mod metered;
