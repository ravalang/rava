use rava_source::{canonical, configuration::*, package_identity::*};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::sync::{Arc, LazyLock};
#[path = "complete_content/configuration.rs"]
mod configuration;
const MAX: usize = 32 * 1024 * 1024;
static CATALOG: LazyLock<Arc<CheckedToolchainCatalog>> =
    LazyLock::new(|| Arc::new(configuration::admitted(CatalogAllowance::default()).unwrap()));
fn hash(bytes: &[u8]) -> Digest {
    Digest::parse(&format!("{:x}", Sha256::digest(bytes))).unwrap()
}
fn selected(
    name: Option<&str>,
    features: &[&str],
    target: &str,
    profile: BuildProfile,
) -> CheckedConfiguration {
    CATALOG
        .select(
            ConfigurationSelection {
                root_configuration: name,
                root_features: features,
                target,
                profile,
            },
            MAX,
        )
        .unwrap()
}
fn fixture() -> Value {
    json!({"schema":"rava.local-content","version":1,"value":{
        "files":[
            {"digest":hash(b"one").as_str(),"length":3,"path":"a.rava"},
            {"digest":hash(b"two").as_str(),"length":3,"path":"b.rava"},
            {"digest":hash(b"fixed").as_str(),"length":5,"path":"fixed.rava"}],
        "manifest":{
            "build":{"schema":1,"features":["alpha"],"configurations":[
                {"name":"linux","target":"aarch64-unknown-linux-gnu","profile":"release","features":[]},
                {"name":"mac","target":"aarch64-apple-darwin","profile":"development","features":["alpha"]}],
                "modules":[{"domain":"Application","alternatives":[
                    {"configuration":"linux","path":"b.rava"},
                    {"configuration":"mac","path":"a.rava"}]}]},
            "dependencies":[], "modules":[{"domain":"Application","path":"a.rava"},{"domain":"Fixed","path":"fixed.rava"}],
            "native":null,"package":null,"project":{"language":"0.0.1","markdown":"commonmark-0.31.2-safe","unicode":"16.0.0"},"standard":[]}}})
}
fn parts(value: &Value) -> (CheckedInstanceGraph, Vec<InstanceContent>) {
    let bytes = canonical::encode(value, MAX).unwrap();
    let instance = Instance::Local {
        local_content_digest: hash(&bytes),
        semantic_context: SemanticContext {
            language_profile: CATALOG.record().language_profile.clone(),
            standard_bundle_digest: None,
        },
        dependencies: vec![],
    };
    let id = instance.digest().unwrap();
    let modules = ["Application", "Fixed"]
        .iter()
        .map(|domain| ModuleId {
            owner: ModuleOwner::Local {
                instance: id.clone(),
            },
            domain: (*domain).into(),
        })
        .collect();
    let graph =
        CheckedInstanceGraph::admit(id.clone(), vec![(id.clone(), instance)], modules).unwrap();
    (
        graph,
        vec![InstanceContent::Local {
            instance: id,
            canonical_content: bytes,
        }],
    )
}
fn admit(value: &Value) -> Result<CompleteContentGraph, InputError> {
    let (graph, input) = parts(value);
    CompleteContentGraph::admit_with_metadata_limit(&graph, input, MAX)
}
#[test]
fn complete_union_preserves_owners_and_exact_selected_paths() {
    let value = fixture();
    let (graph, input) = parts(&value);
    let complete = CompleteContentGraph::admit_with_metadata_limit(&graph, input, MAX).unwrap();
    assert_eq!(complete.modules(), graph.modules());
    assert_eq!(complete.sources().len(), 3);
    let owner = graph.root();
    assert_eq!(
        complete.row_names(owner).unwrap().collect::<Vec<_>>(),
        vec![Some("linux"), Some("mac")]
    );
    for (name, features, target, profile, path) in [
        (
            "linux",
            &[][..],
            "aarch64-unknown-linux-gnu",
            BuildProfile::Release,
            "b.rava",
        ),
        (
            "mac",
            &["alpha"][..],
            "aarch64-apple-darwin",
            BuildProfile::Development,
            "a.rava",
        ),
    ] {
        let configuration = selected(Some(name), features, target, profile);
        let choice = complete.select(&configuration, MAX).unwrap();
        assert!(std::ptr::eq(choice.configuration(), &configuration));
        assert_eq!(choice.source(&graph.modules()[0]).unwrap().path(), path);
        assert_eq!(choice.row_name(owner), Some(name));
        assert_eq!(choice.sources().count(), 2);
        let row = complete.source_row(owner, Some(name), MAX).unwrap();
        assert_eq!(row.name(), Some(name));
        assert_eq!(row.target(), Some(target));
        assert_eq!(row.profile(), Some(profile));
        assert_eq!(
            row.sources().map(ContentModule::path).collect::<Vec<_>>(),
            vec![path, "fixed.rava"]
        );
    }
    assert!(complete.row_names(&hash(b"other")).is_none());
    assert!(complete.source_row(owner, None, MAX).is_err());
    assert!(complete.source_row(owner, Some("missing"), MAX).is_err());
    assert!(complete.source(&graph.modules()[0], "fixed.rava").is_none());
}
#[test]
fn selection_requires_exact_root_tuple_and_never_changes_complete_identity() {
    let value = fixture();
    let complete = admit(&value).unwrap();
    for (name, features, target, profile) in [
        (
            None,
            &[][..],
            "aarch64-apple-darwin",
            BuildProfile::Development,
        ),
        (
            Some("mac"),
            &[][..],
            "aarch64-apple-darwin",
            BuildProfile::Development,
        ),
        (
            Some("mac"),
            &["alpha"][..],
            "aarch64-unknown-linux-gnu",
            BuildProfile::Development,
        ),
        (
            Some("mac"),
            &["alpha"][..],
            "aarch64-apple-darwin",
            BuildProfile::Release,
        ),
        (
            Some("missing"),
            &[][..],
            "aarch64-apple-darwin",
            BuildProfile::Development,
        ),
    ] {
        assert!(
            complete
                .select(&selected(name, features, target, profile), MAX)
                .is_err()
        );
    }
    let (before, _) = parts(&value);
    let mut altered = value.clone();
    altered["value"]["files"][1]["digest"] = hash(b"altered inactive").as_str().into();
    let (after, _) = parts(&altered);
    assert_ne!(before.root(), after.root());
}
#[test]
fn legacy_guard_and_build_null_parity_are_preserved() {
    let value = fixture();
    let (graph, input) = parts(&value);
    assert!(CheckedContentGraph::admit(&graph, input).is_err());
    let mut fixed = value;
    fixed["value"]["manifest"]["build"] = Value::Null;
    fixed["value"]["files"].as_array_mut().unwrap().remove(1);
    let (graph, input) = parts(&fixed);
    let legacy = CheckedContentGraph::admit(&graph, input).unwrap();
    let (graph, input) = parts(&fixed);
    let complete = CompleteContentGraph::admit_with_metadata_limit(&graph, input, MAX).unwrap();
    for (a, b) in legacy.modules().iter().zip(complete.sources()) {
        assert_eq!(a.module(), b.module());
        assert_eq!(a.path(), b.path());
        assert_eq!(a.length(), b.length());
        assert_eq!(a.digest(), b.digest());
    }
    assert_eq!(
        complete
            .row_names(graph.root())
            .unwrap()
            .collect::<Vec<_>>(),
        vec![None]
    );
    assert_eq!(
        complete
            .source_row(graph.root(), None, MAX)
            .unwrap()
            .sources()
            .count(),
        2
    );
    assert!(complete.source_row(graph.root(), Some("mac"), MAX).is_err());
    let plain = selected(None, &[], "aarch64-apple-darwin", BuildProfile::Development);
    assert!(complete.select(&plain, MAX).is_ok());
    assert!(
        complete
            .select(
                &selected(
                    Some("mac"),
                    &[],
                    "aarch64-apple-darwin",
                    BuildProfile::Development
                ),
                MAX
            )
            .is_err()
    );
    for (a, b) in legacy.contents().iter().zip(complete.contents()) {
        match (a, b) {
            (
                InstanceContent::Local {
                    canonical_content: a,
                    ..
                },
                InstanceContent::Local {
                    canonical_content: b,
                    ..
                },
            ) => assert_eq!(a, b),
            _ => panic!(),
        }
    }
}
#[test]
fn normalized_build_and_source_mutations_are_rejected_after_rehashing() {
    let changes: [(&str, Value); 27] = [
        ("/value/manifest/build/schema", json!(2)),
        ("/value/manifest/build/features", json!(["alpha", "alpha"])),
        ("/value/manifest/build/features", json!(["Beta"])),
        (
            "/value/manifest/build/features",
            json!(["a", "b", "c", "d", "e", "f", "g"]),
        ),
        ("/value/manifest/build/configurations", json!([])),
        ("/value/manifest/build/configurations/0/name", json!("mac")),
        (
            "/value/manifest/build/configurations/0/name",
            json!("Linux"),
        ),
        (
            "/value/manifest/build/configurations/0/target",
            json!("unknown"),
        ),
        (
            "/value/manifest/build/configurations/0/profile",
            json!("fast"),
        ),
        (
            "/value/manifest/build/configurations/0/features",
            json!(["beta"]),
        ),
        (
            "/value/manifest/build/configurations/1/features",
            json!(["alpha", "alpha"]),
        ),
        ("/value/manifest/build/modules/0/domain", json!("Foreign")),
        ("/value/manifest/build/modules/0/alternatives", json!([])),
        (
            "/value/manifest/build/modules/0/alternatives/0/configuration",
            json!("mac"),
        ),
        (
            "/value/manifest/build/modules/0/alternatives/0/path",
            json!("missing.rava"),
        ),
        (
            "/value/manifest/build/modules/0/alternatives/1/path",
            json!("b.rava"),
        ),
        (
            "/value/manifest/build/modules/0/alternatives/0/path",
            json!("fixed.rava"),
        ),
        ("/value/files/0/path", json!("../a.rava")),
        ("/value/files/0/path", json!("a.txt")),
        ("/value/files/0/digest", json!("bad")),
        ("/value/files/0/length", json!(-1)),
        ("/value/files/0/length", json!(16 * 1024 * 1024)),
        ("/value/files/1/path", json!("A.rava")),
        ("/value/manifest/modules/0/domain", json!("Other")),
        ("/value/manifest/modules/1/path", json!("a.rava")),
        ("/value/manifest/native", json!({})),
        ("/value/manifest/standard", json!(["Rava.String"])),
    ];
    for (pointer, replacement) in changes {
        let mut value = fixture();
        *value.pointer_mut(pointer).unwrap() = replacement;
        assert!(admit(&value).is_err(), "{pointer}: {value}");
    }
    for pointer in [
        "/value/manifest/build",
        "/value/manifest/build/configurations/0",
        "/value/manifest/build/modules/0",
        "/value/manifest/build/modules/0/alternatives/0",
        "/value/files/0",
    ] {
        let mut value = fixture();
        value
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("extra".into(), true.into());
        assert!(admit(&value).is_err(), "{pointer}");
    }
    let mut value = fixture();
    let first = value["value"]["manifest"]["build"]["configurations"][0].clone();
    value["value"]["manifest"]["build"]["configurations"][1] = first;
    value["value"]["manifest"]["build"]["configurations"][1]["name"] = "mac".into();
    assert!(admit(&value).is_err());
}
#[test]
fn complete_admission_and_selected_indexes_obey_exact_shared_allowances() {
    let value = fixture();
    let (mut low, mut high) = (0, MAX - 4096);
    while low < high {
        let middle = low + (high - low) / 2;
        let (graph, input) = parts(&value);
        if CompleteContentGraph::admit_with_metadata_limit(&graph, input, middle).is_ok() {
            high = middle
        } else {
            low = middle + 1
        }
    }
    let (graph, input) = parts(&value);
    let complete = CompleteContentGraph::admit_with_metadata_limit(&graph, input, low).unwrap();
    assert!(low > graph.metadata_bytes() + complete.metadata_bytes());
    let (graph, input) = parts(&value);
    assert!(
        CompleteContentGraph::admit_with_metadata_limit(&graph, input, low - 1)
            .unwrap_err()
            .is_limit()
    );
    let configuration = selected(
        Some("mac"),
        &["alpha"],
        "aarch64-apple-darwin",
        BuildProfile::Development,
    );
    let result = complete.select(&configuration, MAX).unwrap();
    let required = result.metadata_bytes();
    drop(result);
    assert_eq!(
        complete
            .select(&configuration, required)
            .unwrap()
            .metadata_bytes(),
        required
    );
    assert!(
        complete
            .select(&configuration, required - 1)
            .unwrap_err()
            .is_limit()
    );
    let row = complete.source_row(graph.root(), Some("mac"), MAX).unwrap();
    let required = row.metadata_bytes();
    drop(row);
    assert!(
        complete
            .source_row(graph.root(), Some("mac"), required)
            .is_ok()
    );
    assert!(
        complete
            .source_row(graph.root(), Some("mac"), required - 1)
            .unwrap_err()
            .is_limit()
    );
}

fn paired(root: &Value, child: &Value) -> (CheckedInstanceGraph, Vec<InstanceContent>) {
    let child_bytes = canonical::encode(child, MAX).unwrap();
    let context = SemanticContext {
        language_profile: CATALOG.record().language_profile.clone(),
        standard_bundle_digest: None,
    };
    let child_instance = Instance::Local {
        local_content_digest: hash(&child_bytes),
        semantic_context: context.clone(),
        dependencies: vec![],
    };
    let child_id = child_instance.digest().unwrap();
    let mut root = root.clone();
    root["value"]["manifest"]["dependencies"] =
        json!([{"alias":"Library","instance":child_id.as_str(),"kind":"local"}]);
    let root_bytes = canonical::encode(&root, MAX).unwrap();
    let root_instance = Instance::Local {
        local_content_digest: hash(&root_bytes),
        semantic_context: context,
        dependencies: vec![InstanceDependency {
            alias: Alias::parse("Library").unwrap(),
            instance: child_id.clone(),
        }],
    };
    let root_id = root_instance.digest().unwrap();
    let mut modules = Vec::new();
    for domain in ["Application", "Fixed"] {
        let mut owners = [root_id.clone(), child_id.clone()];
        owners.sort();
        for instance in owners {
            modules.push(ModuleId {
                domain: domain.into(),
                owner: ModuleOwner::Local { instance },
            })
        }
    }
    let mut instances = vec![
        (root_id.clone(), root_instance),
        (child_id.clone(), child_instance),
    ];
    instances.sort_by(|a, b| a.0.cmp(&b.0));
    let mut input = vec![
        InstanceContent::Local {
            instance: root_id.clone(),
            canonical_content: root_bytes,
        },
        InstanceContent::Local {
            instance: child_id,
            canonical_content: child_bytes,
        },
    ];
    input.sort_by(|a, b| a.instance().cmp(b.instance()));
    (
        CheckedInstanceGraph::admit(root_id, instances, modules).unwrap(),
        input,
    )
}
#[test]
fn dependency_rows_are_feature_free_and_selected_without_a_cartesian_product() {
    let root = fixture();
    let mut child = fixture();
    child["value"]["manifest"]["package"] =
        json!({"name":"helper","version":"1.0.0","exports":["Application"]});
    child["value"]["manifest"]["build"]["features"] = json!([]);
    child["value"]["manifest"]["build"]["configurations"][1]["features"] = json!([]);
    let (graph, input) = paired(&root, &child);
    let complete = CompleteContentGraph::admit_with_metadata_limit(&graph, input, MAX).unwrap();
    assert_eq!(complete.sources().len(), 6);
    assert_eq!(complete.modules().len(), 4);
    let configuration = selected(
        Some("mac"),
        &["alpha"],
        "aarch64-apple-darwin",
        BuildProfile::Development,
    );
    let selection = complete.select(&configuration, MAX).unwrap();
    assert_eq!(selection.sources().count(), 4);
    for (id, _) in graph.instances() {
        assert_eq!(selection.row_name(id), Some("mac"));
        assert_eq!(
            complete
                .source_row(id, Some("linux"), MAX)
                .unwrap()
                .sources()
                .count(),
            2
        );
    }
    child["value"]["manifest"]["build"]["features"] = json!(["alpha"]);
    let (graph, input) = paired(&root, &child);
    let complete = CompleteContentGraph::admit_with_metadata_limit(&graph, input, MAX).unwrap();
    assert!(complete.select(&configuration, MAX).is_err());
    child["value"]["manifest"]["build"]["features"] = json!([]);
    child["value"]["manifest"]["build"]["configurations"][1]["profile"] = "release".into();
    let (graph, input) = paired(&root, &child);
    let complete = CompleteContentGraph::admit_with_metadata_limit(&graph, input, MAX).unwrap();
    assert!(complete.select(&configuration, MAX).is_err());
    // Source checking visits that declared row independently of native selection.
    let child = graph
        .instances()
        .iter()
        .find(|(id, _)| id != graph.root())
        .unwrap()
        .0
        .clone();
    assert_eq!(
        complete
            .source_row(&child, Some("mac"), MAX)
            .unwrap()
            .profile(),
        Some(BuildProfile::Release)
    );
}
#[test]
fn repeated_alternative_paths_and_unicode_spelling_keep_one_original() {
    let mut value = fixture();
    value["value"]["files"].as_array_mut().unwrap().remove(1);
    value["value"]["manifest"]["build"]["modules"][0]["alternatives"][0]["path"] = "a.rava".into();
    assert_eq!(admit(&value).unwrap().sources().len(), 2);
    for pointer in [
        "/value/files/0/path",
        "/value/manifest/modules/0/path",
        "/value/manifest/build/modules/0/alternatives/0/path",
        "/value/manifest/build/modules/0/alternatives/1/path",
    ] {
        *value.pointer_mut(pointer).unwrap() = "café🌱.rava".into();
    }
    assert_eq!(admit(&value).unwrap().sources()[0].path(), "café🌱.rava");
    let files = value["value"]["files"].as_array_mut().unwrap();
    let mut alias = files[0].clone();
    alias["path"] = "CAFÉ🌱.rava".into();
    files.push(alias);
    files.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    assert!(admit(&value).is_err());
}
#[test]
fn count_and_byte_ceilings_include_inactive_sources_before_selection() {
    let mut value = fixture();
    value["value"]["files"][0]["length"] = json!(16 * 1024 * 1024 - 8);
    assert!(admit(&value).is_ok());
    value["value"]["files"][0]["length"] = json!(16 * 1024 * 1024 - 7);
    assert!(admit(&value).unwrap_err().is_limit());
    let mut value = fixture();
    let row = value["value"]["files"][0].clone();
    value["value"]["files"] = Value::Array(
        (0..257)
            .map(|i| {
                let mut row = row.clone();
                row["path"] = format!("source{i:03}.rava").into();
                row
            })
            .collect(),
    );
    assert!(admit(&value).unwrap_err().is_limit());
    let mut value = fixture();
    let row = value["value"]["manifest"]["build"]["configurations"][0].clone();
    value["value"]["manifest"]["build"]["configurations"] = Value::Array(
        (0..65)
            .map(|i| {
                let mut row = row.clone();
                row["name"] = format!("row{i:03}").into();
                row
            })
            .collect(),
    );
    assert!(admit(&value).unwrap_err().is_limit());
}

#[test]
fn exactly_256_sources_and_64_rows_keep_four_nominal_modules() {
    let mut value = fixture();
    let mut rows = Vec::new();
    let mut files = Vec::new();
    let mut modules = Vec::new();
    let mut alternatives = Vec::new();
    for row in 0..64 {
        rows.push(json!({"name":format!("row{row:02}"),"target":"aarch64-apple-darwin","profile":"development","features":(0..6).filter(|bit|row & (1<<bit)!=0).map(|bit|format!("f{bit}")).collect::<Vec<_>>()}));
    }
    for domain in ["A", "B", "C", "D"] {
        modules.push(json!({"domain":domain,"path":format!("{domain}/row00.rava")}));
        let mut choices = Vec::new();
        for row in 0..64 {
            let path = format!("{domain}/row{row:02}.rava");
            files.push(json!({"path":path,"length":1,"digest":hash(b"a").as_str()}));
            choices.push(json!({"configuration":format!("row{row:02}"),"path":path}));
        }
        alternatives.push(json!({"domain":domain,"alternatives":choices}));
    }
    value["value"]["files"] = Value::Array(files);
    value["value"]["manifest"]["modules"] = Value::Array(modules);
    value["value"]["manifest"]["build"] = json!({"schema":1,"features":["f0","f1","f2","f3","f4","f5"],"configurations":rows,"modules":alternatives});
    let bytes = canonical::encode(&value, MAX).unwrap();
    let instance = Instance::Local {
        local_content_digest: hash(&bytes),
        semantic_context: SemanticContext {
            language_profile: CATALOG.record().language_profile.clone(),
            standard_bundle_digest: None,
        },
        dependencies: vec![],
    };
    let id = instance.digest().unwrap();
    let modules = ["A", "B", "C", "D"]
        .iter()
        .map(|domain| ModuleId {
            domain: (*domain).into(),
            owner: ModuleOwner::Local {
                instance: id.clone(),
            },
        })
        .collect();
    let graph =
        CheckedInstanceGraph::admit(id.clone(), vec![(id.clone(), instance)], modules).unwrap();
    let complete = CompleteContentGraph::admit_with_metadata_limit(
        &graph,
        vec![InstanceContent::Local {
            instance: id,
            canonical_content: bytes,
        }],
        MAX,
    )
    .unwrap();
    assert_eq!(complete.modules().len(), 4);
    assert_eq!(complete.sources().len(), 256);
    assert_eq!(complete.row_names(graph.root()).unwrap().count(), 64);
    for row in ["row00", "row31", "row63"] {
        let row = complete.source_row(graph.root(), Some(row), MAX).unwrap();
        assert_eq!(row.sources().count(), 4);
    }
    let configuration = selected(
        Some("row63"),
        &["f0", "f1", "f2", "f3", "f4", "f5"],
        "aarch64-apple-darwin",
        BuildProfile::Development,
    );
    assert_eq!(
        complete
            .select(&configuration, MAX)
            .unwrap()
            .sources()
            .count(),
        4
    );
}
