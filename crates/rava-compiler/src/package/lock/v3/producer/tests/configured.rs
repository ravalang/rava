use super::*;
use rava_source::configuration::{BuildProfile, ConfigurationSelection, MAX_CONFIGURATION_BYTES};

fn selected() -> Arc<CheckedConfiguration> {
    Arc::new(
        configuration_fixture::catalog(crate::package::hash)
            .select(
                ConfigurationSelection {
                    root_configuration: Some("standard"),
                    root_features: &[],
                    target: rava_stdlib::TARGET,
                    profile: BuildProfile::Development,
                },
                MAX_CONFIGURATION_BYTES,
            )
            .unwrap(),
    )
}
fn build(domain: &str, primary: &str, alternate: &str, root: bool) -> String {
    let other_target = if rava_stdlib::TARGET == "aarch64-unknown-linux-gnu" {
        "aarch64-apple-darwin"
    } else {
        "aarch64-unknown-linux-gnu"
    };
    format!(
        "[build]\nschema=1\nfeatures={}\n[[build.configurations]]\nname='standard'\ntarget='{}'\nfeatures=[]\nprofile='development'\n[[build.configurations]]\nname='compact'\ntarget='{}'\nfeatures={}\nprofile='development'\n[build.modules.'{domain}']\nalternatives=[{{configuration='standard',path='{primary}'}},{{configuration='compact',path='{alternate}'}}]\n",
        if root { "['compact']" } else { "[]" },
        rava_stdlib::TARGET,
        if root {
            rava_stdlib::TARGET
        } else {
            other_target
        },
        if root { "['compact']" } else { "[]" },
    )
}
fn family(root: &str, dependency_only: bool, alternate: u32) -> Package {
    let app_build = if dependency_only {
        String::new()
    } else {
        build("App", "main.rava", "other.rava", true)
    };
    let library_build = if dependency_only {
        build("Library", "library.rava", "other.rava", false)
    } else {
        String::new()
    };
    let app = "domain App\nimport Child.Library as Library\npublic type Token has\n  private value of Int\ndef helper() ret Int =\n  return 7\ndef main() ret Int =\n  return call Library.answer()\n";
    let library = "domain Library\npublic type Token has\n  private value of Int\ndef helper() ret Int =\n  return 7\npublic def answer() ret Int =\n  return call helper()\n";
    let mut nodes = vec![SnapshotNodeInput {
        manifest: source(&format!("{root}/app/rava.toml"), &format!("{HEADER}[modules]\nApp='main.rava'\n[dependencies.Child]\npath='../library/rava.toml'\n{app_build}")).as_ref().clone(),
        files: vec![("main.rava".into(), source(&format!("{root}/app/main.rava"), app).as_ref().clone())],
        local_edges: vec![("Child".into(), 1)],
    }, SnapshotNodeInput {
        manifest: source(&format!("{root}/library/rava.toml"), &format!("{HEADER}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='library.rava'\n{library_build}")).as_ref().clone(),
        files: vec![("library.rava".into(), source(&format!("{root}/library/library.rava"), library).as_ref().clone())],
        local_edges: vec![],
    }];
    let (index, original) = if dependency_only {
        (1, library)
    } else {
        (0, app)
    };
    let alternate = original.replace("return 7", &format!("return {alternate}"));
    nodes[index].files.push((
        "other.rava".into(),
        source(
            &format!(
                "{root}/{}/other.rava",
                if dependency_only { "library" } else { "app" }
            ),
            &alternate,
        )
        .as_ref()
        .clone(),
    ));
    Package::from_immutable_inputs(
        nodes,
        vec![],
        if dependency_only {
            config()
        } else {
            selected()
        },
        8192,
    )
    .unwrap()
}
fn context(package: &Package) -> Value {
    let value = package
        .resolved_sources()
        .unwrap()
        .instances()
        .semantic_context();
    json!({"language_profile": value.language_profile,
        "standard_bundle_digest": value.standard_bundle_digest.as_ref().map(Digest::as_str)})
}
fn object(schema: &str, value: Value) -> Vec<u8> {
    encode(&json!({"schema":schema, "version":1, "value":value}))
}

#[test]
fn buildless_activation_preserves_the_ordinary_v3_evidence_preimages() {
    let package = package("/ordinary-preimages", "42", false, config());
    let envelope = envelope(&package);
    assert!(envelope.source_graph().content().contracts().is_some());
    let lock = CheckedLock::build(&package, &envelope, super::super::super::METADATA).unwrap();
    let program = package.compile(None).unwrap();
    let interfaces = package
        .interfaces_with_metadata_limit(&program, super::super::super::METADATA)
        .unwrap();
    let expected_family = object(
        "rava.configuration-family",
        json!({"build":null,"semantic_context":context(&package)}),
    );
    let expected_context = object(
        "rava.source-context",
        json!({"row":null,"semantic_context":context(&package)}),
    );
    for ((instance, _), evidence) in envelope
        .source_graph()
        .instances()
        .instances()
        .iter()
        .zip(&lock.evidence)
    {
        assert_eq!(evidence.family, expected_family);
        assert_eq!(
            evidence.family_digest.as_str(),
            crate::package::hash(&expected_family)
        );
        assert_eq!(evidence.contexts.len(), 1);
        assert_eq!(evidence.contexts[0].bytes, expected_context);
        assert_eq!(
            evidence.contexts[0].digest.as_str(),
            crate::package::hash(&expected_context)
        );
        let rows: Vec<_> = interfaces
            .iter()
            .filter_map(|(owner, value)| match owner {
                ModuleIdentity::Local {
                    instance: actual,
                    domain,
                } if actual == instance.as_str() => {
                    Some(json!({"domain":domain,"interface":value}))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            evidence.interface,
            object("rava.common-interface", json!(rows))
        );
    }
}

#[test]
fn configured_evidence_binds_complete_rows_inactive_sources_and_exact_common_contracts() {
    for dependency_only in [false, true] {
        let package = family("/complete-lock-family", dependency_only, 8);
        let envelope = envelope(&package);
        let graph = envelope.source_graph();
        assert_eq!(graph.content().checked_row_count(), Some(3));
        let lock = CheckedLock::build(&package, &envelope, super::super::super::METADATA).unwrap();
        let record: Value = serde_json::from_slice(lock.bytes()).unwrap();
        let mut count = 0;
        for (row, evidence) in record["interface_evidence"]
            .as_array()
            .unwrap()
            .iter()
            .zip(&lock.evidence)
        {
            let instance = row["instance"].as_str().unwrap();
            let node = graph
                .normalized_nodes()
                .iter()
                .find(|node| node.instance_digest().as_str() == instance)
                .unwrap();
            let normalized: Value = serde_json::from_slice(node.manifest_bytes()).unwrap();
            let build = normalized["value"]["build"].clone();
            assert_eq!(
                evidence.family,
                object(
                    "rava.configuration-family",
                    json!({"build":build,"semantic_context":context(&package)})
                )
            );
            let expected_rows: Vec<Value> = if build.is_null() {
                vec![Value::Null]
            } else {
                build["configurations"].as_array().unwrap().clone()
            };
            let mut expected_contexts: Vec<_> = expected_rows
                .into_iter()
                .map(|row| {
                    let bytes = object(
                        "rava.source-context",
                        json!({"row":row,"semantic_context":context(&package)}),
                    );
                    (crate::package::hash(&bytes), bytes)
                })
                .collect();
            expected_contexts.sort_unstable_by(|left, right| left.0.cmp(&right.0));
            count += expected_contexts.len();
            assert_eq!(
                evidence
                    .contexts
                    .iter()
                    .map(|context| (context.digest.as_str(), context.bytes.as_slice()))
                    .collect::<Vec<_>>(),
                expected_contexts
                    .iter()
                    .map(|(digest, bytes)| (digest.as_str(), bytes.as_slice()))
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                row["checked_contexts"],
                json!(
                    expected_contexts
                        .iter()
                        .map(|(digest, _)| digest)
                        .collect::<Vec<_>>()
                )
            );
            let common: Vec<_> = graph.content().contracts().unwrap().iter().filter_map(|contract| match contract.owner() {
                ModuleIdentity::Local { instance: actual, domain } if actual == instance => {
                    assert_eq!(contract.digest(), crate::package::hash(contract.canonical_bytes()));
                    Some(json!({"domain":domain,"interface":serde_json::from_slice::<Value>(contract.canonical_bytes()).unwrap()}))
                }
                _ => None,
            }).collect();
            assert_eq!(
                evidence.interface,
                object("rava.common-interface", json!(common))
            );
            let physical = &graph.discovery().nodes()[node.node().number() as usize];
            let indexed: Value = serde_json::from_slice(&evidence.source).unwrap();
            assert_eq!(
                indexed["value"]["files"].as_array().unwrap().len(),
                physical.files().len()
            );
            if physical.files().len() == 2 {
                assert!(
                    indexed["value"]["files"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|file| file["path"] == "other.rava")
                );
            }
        }
        assert_eq!(count, 3);
        let mut tampered = record;
        tampered["interface_evidence"][0]["common_interface_digest"] = json!("0".repeat(64));
        let bytes = encode(&tampered);
        assert!(
            !lock.matches(&super::super::super::LockDocument::read(&bytes, bytes.len()).unwrap())
        );
    }
}

#[test]
fn configured_retention_and_replay_use_inactive_originals_after_source_removal() {
    use crate::package::local::envelope::restored::StoredLocalRequest;
    use rava_host::source_files::store::ObjectClass;
    let cache = Cache::new();
    let store = cache.store();
    let package = family("/removed-family", true, 8);
    let envelope = envelope(&package);
    let lock =
        CheckedLock::build_and_retain(&package, &envelope, &store, super::super::super::METADATA)
            .unwrap();
    for node in envelope.source_graph().discovery().nodes() {
        for file in node.files() {
            assert_eq!(
                store
                    .read_bounded(
                        ObjectClass::Object,
                        file.digest().as_str(),
                        file.length() as usize
                    )
                    .unwrap()
                    .bytes(),
                file.source().text().as_bytes()
            );
        }
    }
    for (digest, bytes) in lock.evidence_objects() {
        assert_eq!(
            store
                .read_bounded(ObjectClass::Object, digest, bytes.len())
                .unwrap()
                .bytes(),
            bytes
        );
    }
    let validated = super::super::super::validation::validate(
        &package,
        lock.bytes(),
        &store,
        package.metadata_bytes() + lock.metadata_bytes() + lock.bytes().len(),
        |_, _| panic!("same selected Configuration"),
    )
    .unwrap();
    assert_eq!(validated.checked().bytes(), lock.bytes());
    let restore = || {
        let at = package.manifest_source.span(0..0).ok();
        let retained = package.metadata_bytes() + lock.metadata_bytes()
            - package.configuration().unwrap().metadata_bytes()
            - 2 * size_of::<usize>();
        StoredLocalRequest::open(&store, envelope.request_digest().as_str(), retained, at).and_then(
            |request| {
                request.restore(
                    &store,
                    package.configuration().unwrap().clone(),
                    retained,
                    at,
                )
            },
        )
    };
    let replayed = restore().unwrap();
    let replayed_package = replayed.package();
    assert_eq!(
        CheckedLock::build(
            replayed_package,
            &super::envelope(replayed_package),
            super::super::super::METADATA
        )
        .unwrap()
        .bytes(),
        lock.bytes()
    );
    drop(replayed);

    let moved = family("/relocated-family", true, 8);
    assert_eq!(
        CheckedLock::build(
            &moved,
            &super::envelope(&moved),
            super::super::super::METADATA
        )
        .unwrap()
        .bytes(),
        lock.bytes()
    );
    let changed = family("/removed-family", true, 9);
    let changed = CheckedLock::build(
        &changed,
        &super::envelope(&changed),
        super::super::super::METADATA,
    )
    .unwrap();
    assert_ne!(changed.bytes(), lock.bytes());
    assert!(!changed.matches(
        &super::super::super::LockDocument::read(lock.bytes(), lock.metadata_bytes()).unwrap()
    ));
    let inactive = envelope
        .source_graph()
        .discovery()
        .nodes()
        .iter()
        .flat_map(|node| node.files())
        .find(|file| file.path().as_str() == "other.rava")
        .unwrap();
    let path = cache
        .0
        .join("objects/sha256")
        .join(inactive.digest().as_str());
    std::fs::write(&path, b"corrupt").unwrap();
    let error = restore()
        .err()
        .expect("corrupt inactive original is read during restoration");
    assert_eq!(error.code, "E_MANIFEST");
    assert!(
        error
            .message
            .contains("differs from its recorded digest or byte length")
    );
    assert_eq!(std::fs::read(path).unwrap(), b"corrupt");
}

#[test]
fn configured_construction_and_publication_admit_exact_nonzero_remaining_capacity() {
    let package = family("/family-budget", false, 8);
    let envelope = envelope(&package);
    let (mut low, mut high) = (0, super::super::super::METADATA);
    while low < high {
        let middle = low + (high - low) / 2;
        if CheckedLock::build(&package, &envelope, middle).is_ok() {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    assert!(low > 0 && low < super::super::super::METADATA);
    let lock = CheckedLock::build(&package, &envelope, low).unwrap();
    assert!(lock.metadata_bytes() <= low);
    assert!(CheckedLock::build(&package, &envelope, low - 1).is_err());
    let cache = Cache::new();
    let store = cache.store();
    let publication = low + store.publication_metadata_bytes();
    assert!(CheckedLock::build_and_retain(&package, &envelope, &store, publication - 1).is_err());
    assert!(cache.empty());
    let exact = CheckedLock::build_and_retain(&package, &envelope, &store, publication).unwrap();
    assert_eq!(exact.bytes(), lock.bytes());
}
