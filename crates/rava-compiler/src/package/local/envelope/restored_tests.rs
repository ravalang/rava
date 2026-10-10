use super::*;
use crate::package::local::envelope::restored::StoredLocalRequest;
use crate::package::lock::v3::producer::CheckedLock;
use rava_host::source_files::store::{InputStore, ObjectClass};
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
                "rava-restored-request-{}-{}",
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
fn retain(store: &InputStore, package: &Package, envelope: &CheckedLocalEnvelope<'_>) {
    CheckedLock::build_and_retain(package, envelope, store, MAX_METADATA_BYTES).unwrap();
}
fn stored(store: &InputStore, bytes: &[u8]) -> String {
    let digest = crate::package::hash(bytes);
    store
        .put(ObjectClass::Object, &digest, bytes, MAX_WIRE)
        .unwrap();
    digest
}
#[test]
fn retained_originals_restore_unicode_and_distinct_equal_copies_without_source_files() {
    let cache = Cache::new();
    let store = cache.store();
    let c = configuration();
    let p = package("/removed/request", 42, "# café 🌱\n", true, c.clone());
    let e = fresh(&p);
    retain(&store, &p, &e);
    let request = StoredLocalRequest::open(&store, e.request_digest().as_str(), 0, None).unwrap();
    assert_eq!(request.configuration_digest(), c.digest());
    assert_eq!(request.request_digest(), e.request_digest());
    assert_eq!(request.bytes(), e.request_bytes());
    assert!(request.metadata_bytes() > request.bytes().len());
    let restored = request.restore(&store, c.clone(), 0, None).unwrap();
    let current = graph(restored.package());
    assert_eq!(fresh(restored.package()).request_bytes(), e.request_bytes());
    assert_eq!(current.instances().root(), graph(&p).instances().root());
    assert_eq!(current.discovery().nodes().len(), 3);
    let left = current.discovery().nodes()[1].files()[0].source();
    let right = current.discovery().nodes()[2].files()[0].source();
    assert_eq!(left.text(), right.text());
    assert_ne!(left.file(), right.file());
    assert_eq!(restored.request().bytes(), e.request_bytes());
    assert!(restored.metadata_bytes() > restored.request().metadata_bytes());
    restored.package().compile(None).unwrap();
    let file =
        fs::File::open(cache.object(current.discovery().nodes()[0].files()[0].digest().as_str()))
            .unwrap();
    assert!(file.try_lock().is_err());
    drop(restored);
    file.try_lock().unwrap();
}

#[test]
fn original_newline_forms_preserve_source_line_indexes() {
    let cache = Cache::new();
    let store = cache.store();
    let c = configuration();
    for text in [
        "domain App\rdef main() ret Int =\r  return 42\r",
        "domain App\r\n# café 🌱\rdef main() ret Int =\n  return 42\r\n",
    ] {
        let original = source("/original/main.rava", text);
        let p = Package::from_immutable_inputs(
            vec![SnapshotNodeInput {
                manifest: source(
                    "/original/rava.toml",
                    &format!("{PROJECT}[modules]\nApp='main.rava'\n"),
                ),
                files: vec![("main.rava".into(), original.clone())],
                local_edges: vec![],
            }],
            vec![],
            c.clone(),
            0,
        )
        .unwrap();
        let e = fresh(&p);
        retain(&store, &p, &e);
        let restored = StoredLocalRequest::open(&store, e.request_digest().as_str(), 0, None)
            .unwrap()
            .restore(&store, c.clone(), 0, None)
            .unwrap();
        let actual = graph(restored.package()).discovery().nodes()[0].files()[0].source();
        assert_eq!(actual.text(), text);
        assert_eq!(actual.line_count(), original.line_count());
        for offset in 0..text.len() {
            if text.is_char_boundary(offset) {
                assert_eq!(
                    actual.position(offset).unwrap(),
                    original.position(offset).unwrap()
                );
            }
        }
        assert_eq!(fresh(restored.package()).request_bytes(), e.request_bytes());
        restored.package().compile(None).unwrap();
    }
}

#[test]
fn maximum_relative_path_keeps_a_bounded_diagnostic_name() {
    let cache = Cache::new();
    let store = cache.store();
    let c = configuration();
    let path = format!("{}.rava", "a".repeat(16_384 - 5));
    let p = Package::from_immutable_inputs(
        vec![SnapshotNodeInput {
            manifest: source(
                "/original/rava.toml",
                &format!("{PROJECT}[modules]\nApp='{path}'\n"),
            ),
            files: vec![(
                path.clone(),
                source(
                    "/original/source",
                    "domain App\ndef main() ret Int =\n  return 42\n",
                ),
            )],
            local_edges: vec![],
        }],
        vec![],
        c.clone(),
        0,
    )
    .unwrap();
    let e = fresh(&p);
    stored(&store, e.request_bytes());
    let node = &graph(&p).discovery().nodes()[0];
    stored(&store, node.manifest_source().text().as_bytes());
    stored(&store, node.files()[0].source().text().as_bytes());
    let restored = StoredLocalRequest::open(&store, e.request_digest().as_str(), 0, None)
        .unwrap()
        .restore(&store, c.clone(), 0, None)
        .unwrap();
    let file = &graph(restored.package()).discovery().nodes()[0].files()[0];
    assert_eq!(file.path().as_str(), path);
    assert!(file.source().name().len() <= 16_384);
    assert!(file.source().name().ends_with(file.digest().as_str()));
    assert_eq!(fresh(restored.package()).request_bytes(), e.request_bytes());
    restored.package().compile(None).unwrap();
}

#[test]
fn source_storage_failures_keep_the_callers_original_anchor() {
    let cache = Cache::new();
    let store = cache.store();
    let c = configuration();
    let p = package("/caller", 42, "", false, c.clone());
    let e = fresh(&p);
    retain(&store, &p, &e);
    let at = p.manifest_source.span(0..0).unwrap();
    let key = graph(&p).discovery().nodes()[0].files()[0]
        .digest()
        .as_str();
    let object = cache.object(key);
    fs::remove_file(&object).unwrap();
    let error = StoredLocalRequest::open(&store, e.request_digest().as_str(), 0, Some(at))
        .unwrap()
        .restore(&store, c.clone(), 0, Some(at))
        .err()
        .unwrap();
    assert!(
        error
            .labels
            .iter()
            .any(|label| label.primary && label.span == at)
    );
    retain(&store, &p, &e);
    fs::write(&object, b"corrupt").unwrap();
    let error = StoredLocalRequest::open(&store, e.request_digest().as_str(), 0, Some(at))
        .unwrap()
        .restore(&store, c, 0, Some(at))
        .err()
        .unwrap();
    assert!(
        error
            .labels
            .iter()
            .any(|label| label.primary && label.span == at)
    );
}

#[test]
fn complete_request_comparison_rejects_alias_input_and_context_substitution() {
    let cache = Cache::new();
    let store = cache.store();
    let c = configuration();
    let p = package("/caller", 42, "", true, c.clone());
    let e = fresh(&p);
    retain(&store, &p, &e);
    let original: Value = serde_json::from_slice(e.request_bytes()).unwrap();
    for case in [
        "alias",
        "input",
        "root",
        "context",
        "configuration",
        "extra",
    ] {
        let mut changed = original.clone();
        match case {
            "alias" => {
                changed["value"]["local_snapshots"][0]["local_edges"][0]["alias"] = json!("Other")
            }
            "input" => {
                changed["value"]["local_snapshots"][1]["input_digest"] = json!("0".repeat(64))
            }
            "root" => changed["value"]["root_manifest_digest"] = json!("0".repeat(64)),
            "context" => changed["value"]["context"]["language_profile"] = json!("different"),
            "configuration" => {
                changed["value"]["selected_build_configuration_digest"] = json!("0".repeat(64))
            }
            "extra" => changed["value"]["local_snapshots"][0]["extra"] = json!(true),
            _ => unreachable!(),
        }
        let key = stored(&store, &encoded(&changed));
        let result = StoredLocalRequest::open(&store, &key, 0, None)
            .and_then(|r| r.restore(&store, c.clone(), 0, None));
        assert!(result.is_err(), "{case}");
    }
}

#[test]
fn immediate_predecessor_restoration_does_not_read_grandparent_objects() {
    let cache = Cache::new();
    let store = cache.store();
    let c = configuration();
    let a = package("/a", 41, "", false, c.clone());
    let ae = fresh(&a);
    retain(&store, &a, &ae);
    let ap =
        CheckedPriorLocalGraph::admit(graph(&a), &c, ae.graph_bytes(), MAX_METADATA_BYTES).unwrap();
    let b = package("/b", 42, "", false, c.clone());
    let be = LocalSelection::begin(&c, Some(&ap))
        .unwrap()
        .finish(graph(&b), MAX_METADATA_BYTES)
        .unwrap();
    retain(&store, &b, &be);
    let bp =
        CheckedPriorLocalGraph::admit(graph(&b), &c, be.graph_bytes(), MAX_METADATA_BYTES).unwrap();
    let current = package("/current", 43, "", false, c.clone());
    let ce = LocalSelection::begin(&c, Some(&bp))
        .unwrap()
        .finish(graph(&current), MAX_METADATA_BYTES)
        .unwrap();
    retain(&store, &current, &ce);
    fs::remove_file(cache.object(ae.request_digest().as_str())).unwrap();
    fs::remove_file(
        cache.object(
            graph(&a).discovery().nodes()[0].files()[0]
                .digest()
                .as_str(),
        ),
    )
    .unwrap();
    let restored = StoredLocalRequest::open(&store, be.request_digest().as_str(), 0, None)
        .unwrap()
        .restore(&store, c.clone(), 0, None)
        .unwrap();
    let prior = CheckedPriorLocalGraph::admit(
        graph(restored.package()),
        &c,
        be.graph_bytes(),
        MAX_METADATA_BYTES,
    )
    .unwrap();
    CheckedLocalEnvelope::verify_stored(
        graph(&current),
        &c,
        ce.request_bytes(),
        ce.graph_bytes(),
        Some(&prior),
        MAX_METADATA_BYTES,
    )
    .unwrap();
    let mut malformed: Value = serde_json::from_slice(be.request_bytes()).unwrap();
    malformed["value"]["previous"]["instances"][0]["dependencies"] = json!([{"alias":"bad"}]);
    let key = stored(&store, &encoded(&malformed));
    assert!(StoredLocalRequest::open(&store, &key, 0, None).is_err());
}

#[test]
fn restoration_respects_the_exact_shared_metadata_boundary() {
    let cache = Cache::new();
    let store = cache.store();
    let c = configuration();
    let p = package("/caller", 42, "", true, c.clone());
    let e = fresh(&p);
    retain(&store, &p, &e);
    let run = |retained| {
        StoredLocalRequest::open(&store, e.request_digest().as_str(), 0, None)
            .unwrap()
            .restore(&store, c.clone(), retained, None)
    };
    assert!(run(0).is_ok());
    let (mut low, mut high) = (0, MAX_METADATA_BYTES);
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        if run(middle).is_ok() {
            low = middle;
        } else {
            high = middle;
        }
    }
    let result = run(low).unwrap();
    assert!(result.metadata_bytes() <= MAX_METADATA_BYTES);
    assert!(run(low + 1).is_err());
    assert!(
        StoredLocalRequest::open(
            &store,
            e.request_digest().as_str(),
            MAX_METADATA_BYTES,
            None
        )
        .is_err()
    );
}

#[test]
fn unicode_paths_and_selected_standard_sources_restore_from_the_object_store() {
    use crate::package::local::CapturedStandardInput;
    let cache = Cache::new();
    let store = cache.store();
    let c = configuration();
    let original_root = cache.0.join("original");
    fs::create_dir(&original_root).unwrap();
    let manifest =
        format!("{PROJECT}[modules]\nApp='Café 🌱.rava'\n[standard]\nmodules=['Rava.String']\n");
    let code = "domain App\nimport Rava.String as Strings\ndef main() ret Nat =\n  return call Strings.grapheme count(of: \"é🌱\")\n";
    fs::write(original_root.join("rava.toml"), &manifest).unwrap();
    fs::write(original_root.join("Café 🌱.rava"), code).unwrap();
    let node = SnapshotNodeInput {
        manifest: source(original_root.join("rava.toml").to_str().unwrap(), &manifest),
        files: vec![(
            "Café 🌱.rava".into(),
            source(original_root.join("Café 🌱.rava").to_str().unwrap(), code),
        )],
        local_edges: vec![],
    };
    let standard = crate::standard::captured_closure(&["Rava.String".into()])
        .unwrap()
        .into_iter()
        .map(|domain| {
            let entry = crate::standard::captured_entry(&domain).unwrap();
            let bytes = rava_stdlib::PAYLOAD_FILES
                .iter()
                .find(|row| row.path == entry.path)
                .unwrap()
                .bytes;
            CapturedStandardInput {
                domain,
                path: entry.path.clone(),
                source: Arc::new(source(
                    &format!("/retained-standard/{}", entry.path),
                    std::str::from_utf8(bytes).unwrap(),
                )),
            }
        })
        .collect();
    let p = Package::from_immutable_inputs(vec![node], standard, c.clone(), 0).unwrap();
    let e = fresh(&p);
    retain(&store, &p, &e);
    fs::remove_dir_all(&original_root).unwrap();
    let restored = StoredLocalRequest::open(&store, e.request_digest().as_str(), 0, None)
        .unwrap()
        .restore(&store, c, 0, None)
        .unwrap();
    assert_eq!(fresh(restored.package()).request_bytes(), e.request_bytes());
    let core = restored.package().compile(None).unwrap();
    assert_eq!(
        rava_reference::execute(&core, Default::default())
            .unwrap()
            .output,
        "2\n"
    );
}
