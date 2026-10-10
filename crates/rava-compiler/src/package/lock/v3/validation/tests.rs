use super::*;
use crate::configuration_fixture;
use crate::package::local::{
    CapturedStandardInput, envelope::LocalSelection, snapshots::SnapshotNodeInput,
};
use rava_host::source_files::store::ObjectClass;
use rava_source::{
    SourceLimit, SourceStore,
    configuration::{BuildProfile, ConfigurationSelection},
};
use serde_json::{Value as Json, json};
use std::{fs, path::PathBuf};

struct Cache(PathBuf);
impl Cache {
    fn new() -> Self {
        use std::{
            os::unix::fs::DirBuilderExt,
            sync::atomic::{AtomicU64, Ordering},
        };
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "rava-lock-validation-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
    fn store(&self) -> InputStore {
        InputStore::open(&self.0).unwrap()
    }
    fn object(&self, digest: &str) -> PathBuf {
        self.0.join("objects/sha256").join(digest)
    }
}
impl Drop for Cache {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn configuration() -> Arc<CheckedConfiguration> {
    Arc::new(configuration_fixture::configuration(crate::package::hash))
}
fn source(name: &str, text: &str) -> Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn package(value: u32, standard: bool, c: Arc<CheckedConfiguration>) -> Package {
    let declaration = if standard {
        "[standard]\nmodules=['Rava.String']\n"
    } else {
        ""
    };
    let manifest = format!(
        "[project]\nname='Café 🌱'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='main.rava'\n{declaration}"
    );
    let nodes = vec![SnapshotNodeInput {
        manifest: source("/original/rava.toml", &manifest).as_ref().clone(),
        files: vec![(
            "main.rava".into(),
            source(
                "/original/main.rava",
                &format!("domain App\ndef main() ret Int =\n  return {value}\n"),
            )
            .as_ref()
            .clone(),
        )],
        local_edges: vec![],
    }];
    let mut standards = vec![];
    if standard {
        for domain in crate::standard::captured_closure(&["Rava.String".into()]).unwrap() {
            let entry = crate::standard::captured_entry(&domain).unwrap();
            let input = rava_stdlib::PAYLOAD_FILES
                .iter()
                .find(|p| p.path == entry.path)
                .unwrap();
            standards.push(CapturedStandardInput {
                domain,
                path: entry.path.clone(),
                source: source(&entry.path, std::str::from_utf8(input.bytes).unwrap()),
            });
        }
    }
    Package::from_immutable_inputs(nodes, standards, c, 0).unwrap()
}
fn envelope<'a>(
    p: &'a Package,
    previous: Option<&'a CheckedPriorLocalGraph<'a>>,
) -> CheckedLocalEnvelope<'a> {
    LocalSelection::begin(p.configuration().unwrap(), previous)
        .unwrap()
        .finish(p.resolved_sources().unwrap(), METADATA)
        .unwrap()
}
fn retain(p: &Package, e: &CheckedLocalEnvelope<'_>, store: &InputStore) -> CheckedLock {
    CheckedLock::build_and_retain(p, e, store, METADATA).unwrap()
}
fn check(
    p: &Package,
    lock: &[u8],
    store: &InputStore,
) -> Result<ValidatedLocalLock, Vec<Diagnostic>> {
    validate(p, lock, store, p.metadata_bytes() + lock.len(), |_, _| {
        panic!("same Configuration must reuse the Package Arc")
    })
}
fn encode(v: &Json) -> Vec<u8> {
    rava_source::canonical::encode(v, super::super::MAXIMUM).unwrap()
}
fn expect_failure(
    p: &Package,
    result: Result<ValidatedLocalLock, Vec<Diagnostic>>,
) -> Vec<Diagnostic> {
    let errors = result.err().expect("rejected lock");
    assert!(!errors.is_empty());
    assert!(
        errors
            .iter()
            .flat_map(|e| &e.labels)
            .all(|l| l.span.file() == p.manifest_source.file()
                || p.modules.values().any(|m| m.source.file() == l.span.file()))
    );
    errors
}

#[test]
fn complete_fresh_lock_rechecks_sources_standard_and_interfaces() {
    let cache = Cache::new();
    let store = cache.store();
    let p = package(42, true, configuration());
    let e = envelope(&p, None);
    let lock = retain(&p, &e, &store);
    let checked = check(&p, lock.bytes(), &store).unwrap();
    assert_eq!(checked.checked().bytes(), lock.bytes());
    assert!(checked.metadata_bytes() >= lock.metadata_bytes());
    let original: Json = serde_json::from_slice(lock.bytes()).unwrap();
    for kind in 0..4 {
        let mut value = original.clone();
        match kind {
            0 => value["interface_evidence"][0]["common_interface_digest"] = json!("0".repeat(64)),
            1 => value["standard"]["modules"][0]["interface_digest"] = json!("0".repeat(64)),
            2 => value["sources"][0]["files"][0]["digest"] = json!("0".repeat(64)),
            _ => value["selected_modules"][0]["source_digest"] = json!("0".repeat(64)),
        }
        let raw = encode(&value);
        LockDocument::read(&raw, p.metadata_bytes() + raw.len()).unwrap();
        assert!(
            expect_failure(&p, check(&p, &raw, &store))
                .iter()
                .any(|e| e.message.contains("complete source and interface"))
        );
    }
    let changed = package(43, true, p.configuration().unwrap().clone());
    expect_failure(&changed, check(&changed, lock.bytes(), &store));
}

#[test]
fn retained_selection_restores_only_its_immediate_predecessor() {
    let cache = Cache::new();
    let store = cache.store();
    let c = configuration();
    let first = package(1, false, c.clone());
    let e1 = envelope(&first, None);
    retain(&first, &e1, &store);
    let g1 = CheckedPriorLocalGraph::admit(
        first.resolved_sources().unwrap(),
        &c,
        e1.graph_bytes(),
        METADATA,
    )
    .unwrap();
    let second = package(2, false, c.clone());
    let e2 = envelope(&second, Some(&g1));
    retain(&second, &e2, &store);
    let g2 = CheckedPriorLocalGraph::admit(
        second.resolved_sources().unwrap(),
        &c,
        e2.graph_bytes(),
        METADATA,
    )
    .unwrap();
    let third = package(3, false, c.clone());
    let e3 = envelope(&third, Some(&g2));
    let lock = retain(&third, &e3, &store);
    fs::remove_file(cache.object(e1.request_digest().as_str())).unwrap();
    let old_source = first.resolved_sources().unwrap().discovery().nodes()[0].files()[0].digest();
    fs::remove_file(cache.object(old_source.as_str())).unwrap();
    assert_eq!(
        check(&third, lock.bytes(), &store)
            .unwrap()
            .checked()
            .bytes(),
        lock.bytes()
    );
    let prior_source =
        second.resolved_sources().unwrap().discovery().nodes()[0].files()[0].digest();
    fs::remove_file(cache.object(prior_source.as_str())).unwrap();
    expect_failure(&third, check(&third, lock.bytes(), &store));
}

#[test]
fn prior_configuration_is_resolved_by_exact_digest_and_shared_allowance() {
    let cache = Cache::new();
    let store = cache.store();
    let c = configuration();
    let newer = Arc::new(
        c.catalog()
            .select(
                ConfigurationSelection {
                    root_configuration: None,
                    root_features: &[],
                    target: &c.record().target,
                    profile: BuildProfile::Release,
                },
                METADATA,
            )
            .unwrap(),
    );
    assert_ne!(c.digest(), newer.digest());
    let prior = package(1, false, c.clone());
    let e1 = envelope(&prior, None);
    retain(&prior, &e1, &store);
    let g1 = CheckedPriorLocalGraph::admit(
        prior.resolved_sources().unwrap(),
        &c,
        e1.graph_bytes(),
        METADATA,
    )
    .unwrap();
    let current = package(2, false, newer.clone());
    let e2 = envelope(&current, Some(&g1));
    let lock = retain(&current, &e2, &store);
    let baseline = current.metadata_bytes() + lock.bytes().len();
    let mut calls = 0;
    validate(
        &current,
        lock.bytes(),
        &store,
        baseline,
        |digest, remaining| {
            calls += 1;
            assert_eq!(digest, c.digest().as_str());
            assert!(remaining < METADATA);
            c.catalog()
                .select(
                    ConfigurationSelection {
                        root_configuration: None,
                        root_features: &[],
                        target: &c.record().target,
                        profile: c.record().profile,
                    },
                    remaining,
                )
                .map(Arc::new)
                .map_err(|_| invalid(None, "Configuration rejected"))
        },
    )
    .unwrap();
    assert_eq!(calls, 1);
    expect_failure(
        &current,
        validate(&current, lock.bytes(), &store, baseline, |_, _| {
            Err(invalid(None, "Retained host selection unavailable."))
        }),
    );
    expect_failure(
        &current,
        validate(&current, lock.bytes(), &store, baseline, |_, _| {
            Ok(newer.clone())
        }),
    );
}

#[test]
fn canonical_request_substitutions_and_foreign_configuration_are_rejected() {
    let cache = Cache::new();
    let store = cache.store();
    let c = configuration();
    let p = package(42, false, c.clone());
    let e = envelope(&p, None);
    let lock = retain(&p, &e, &store);
    let original: Json = serde_json::from_slice(lock.bytes()).unwrap();
    for kind in 0..3 {
        let mut value = original.clone();
        let mut request: Json = serde_json::from_slice(e.request_bytes()).unwrap();
        match kind {
            0 => request["value"]["selected_build_configuration_digest"] = json!("0".repeat(64)),
            1 => {
                request["value"]["local_snapshots"][0]["files"][0]["digest"] = json!("0".repeat(64))
            }
            _ => request["value"]["local_snapshots"][0]["manifest"] = json!("changed"),
        }
        let bytes = encode(&request);
        let key = crate::package::hash(&bytes);
        store
            .put(ObjectClass::Object, &key, &bytes, super::super::MAXIMUM)
            .unwrap();
        value["graph"]["request_digest"] = json!(key);
        expect_failure(&p, check(&p, &encode(&value), &store));
    }
    let mut value = original;
    value["configuration_digest"] = json!("0".repeat(64));
    value["graph"]["selected_build_configuration_digest"] = json!("0".repeat(64));
    fs::remove_file(cache.object(e.request_digest().as_str())).unwrap();
    let errors = expect_failure(&p, check(&p, &encode(&value), &store));
    assert!(errors[0].message.contains("different Configuration"));
}

#[test]
fn complete_validation_admits_exact_remaining_capacity() {
    let cache = Cache::new();
    let store = cache.store();
    let c = configuration();
    let p1 = package(1, false, c.clone());
    let e1 = envelope(&p1, None);
    retain(&p1, &e1, &store);
    let prior = CheckedPriorLocalGraph::admit(
        p1.resolved_sources().unwrap(),
        &c,
        e1.graph_bytes(),
        METADATA,
    )
    .unwrap();
    let p2 = package(2, false, c.clone());
    let e2 = envelope(&p2, Some(&prior));
    let lock = retain(&p2, &e2, &store);
    let base = p2.metadata_bytes() + lock.bytes().len();
    let run = |remaining| {
        validate(
            &p2,
            lock.bytes(),
            &store,
            base + METADATA - remaining,
            |_, _| panic!("same configuration"),
        )
    };
    let (mut low, mut high) = (base, METADATA);
    while low < high {
        let mid = low + (high - low) / 2;
        if run(mid).is_ok() {
            high = mid
        } else {
            low = mid + 1
        }
    }
    let checked = run(low).unwrap();
    assert_eq!(checked.checked().bytes(), lock.bytes());
    let errors = expect_failure(&p2, run(low - 1));
    assert_eq!(errors[0].code, "E_LIMIT", "{errors:?}");
}
