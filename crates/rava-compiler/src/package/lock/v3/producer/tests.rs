use super::*;
use crate::configuration_fixture;
use crate::package::local::{
    CapturedStandardInput, envelope::LocalSelection, snapshots::SnapshotNodeInput,
};
use rava_source::{SourceLimit, SourceSnapshot, SourceStore, configuration::CheckedConfiguration};
use serde_json::json;
use std::sync::Arc;
fn config() -> Arc<CheckedConfiguration> {
    Arc::new(configuration_fixture::configuration(crate::package::hash))
}
fn source(name: &str, text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
}
const HEADER: &str = "[project]\nname='Café 🌱'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
fn package(
    root: &str,
    value: &str,
    standard: bool,
    configuration: Arc<CheckedConfiguration>,
) -> Package {
    package_result(root, value, standard, configuration).unwrap()
}
fn package_result(
    root: &str,
    value: &str,
    standard: bool,
    configuration: Arc<CheckedConfiguration>,
) -> Result<Package, Diagnostic> {
    let mut nodes=vec![SnapshotNodeInput{
        manifest:source(&format!("{root}/app/rava.toml"),&format!("{HEADER}[modules]\nApp='main.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n{}",if standard{"[standard]\nmodules=['Rava.String']\n"}else{""})).as_ref().clone(),
        files:vec![("main.rava".into(),source(&format!("{root}/app/main.rava"),&format!("domain App\nimport Left.Library as Library\ndef main() ret Int =\n  return {value}\n")).as_ref().clone())],local_edges:vec![("Left".into(),1),("Right".into(),2)]
    }];
    for dir in ["left", "right"] {
        nodes.push(SnapshotNodeInput{
        manifest:source(&format!("{root}/{dir}/rava.toml"),&format!("{HEADER}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='library.rava'\n")).as_ref().clone(),
        files:vec![("library.rava".into(),source(&format!("{root}/{dir}/library.rava"),"domain Library\npublic def answer() ret Int =\n  return 7\n").as_ref().clone())],local_edges:vec![]});
    }
    let mut standards = vec![];
    if standard {
        for domain in crate::standard::captured_closure(&["Rava.String".into()]).unwrap() {
            let row = crate::standard::captured_entry(&domain).unwrap();
            let bytes = rava_stdlib::PAYLOAD_FILES
                .iter()
                .find(|p| p.path == row.path)
                .unwrap()
                .bytes;
            standards.push(CapturedStandardInput {
                domain,
                path: row.path.clone(),
                source: source(
                    &format!("/standard/{}", row.path),
                    std::str::from_utf8(bytes).unwrap(),
                ),
            });
        }
    }
    Package::from_immutable_inputs(nodes, standards, configuration, 0)
}
fn envelope(package: &Package) -> CheckedLocalEnvelope<'_> {
    LocalSelection::begin(package.configuration().unwrap(), None)
        .unwrap()
        .finish(package.resolved_sources().unwrap(), super::super::METADATA)
        .unwrap()
}
fn encode(v: &Value) -> Vec<u8> {
    rava_source::canonical::encode(v, super::super::MAXIMUM).unwrap()
}
#[test]
fn complete_record_binds_unique_instances_all_sources_and_checked_evidence() {
    let package = package("/lock", "call Library.answer()", true, config());
    let envelope = envelope(&package);
    let lock = CheckedLock::build(&package, &envelope, super::super::METADATA).unwrap();
    let value: Value = serde_json::from_slice(lock.bytes()).unwrap();
    assert_eq!(encode(&value), lock.bytes());
    assert_eq!(value["schema"], "rava.lock");
    assert_eq!(value["version"], 3);
    assert_eq!(value["sources"].as_array().unwrap().len(), 2);
    assert_eq!(value["interface_evidence"].as_array().unwrap().len(), 2);
    assert_eq!(envelope.source_graph().discovery().nodes().len(), 3);
    assert_eq!(
        value["graph"],
        serde_json::from_slice::<Value>(envelope.graph_bytes()).unwrap()
    );
    assert_eq!(
        value["configuration"],
        serde_json::from_slice::<Value>(envelope.configuration().canonical_bytes()).unwrap()
    );
    assert_eq!(value["selected_modules"].as_array().unwrap().len(), 2);
    for row in value["selected_modules"].as_array().unwrap() {
        assert_eq!(row["module"]["owner"]["kind"], "local");
        assert!(row["module"].get("kind").is_none());
    }
    for row in value["sources"].as_array().unwrap() {
        let g = envelope.source_graph();
        let normalized = g
            .normalized_nodes()
            .iter()
            .find(|n| n.instance_digest().as_str() == row["instance"].as_str().unwrap())
            .unwrap();
        let original = &g.discovery().nodes()[normalized.node().number() as usize];
        let files=original.files().iter().map(|f|json!({"path":f.path().as_str(),"length":f.length(),"digest":f.digest().as_str()})).collect::<Vec<_>>();
        assert_eq!(
            row,
            &json!({"instance":normalized.instance_digest().as_str(),"manifest_digest":normalized.manifest_digest().as_str(),"files":files,"generated":[]})
        );
        let evidence = value["interface_evidence"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["instance"] == row["instance"])
            .unwrap();
        let preimage = json!({"schema":"rava.source-index","version":1,"value":{"files":files,"manifest_digest":normalized.manifest_digest().as_str()}});
        assert_eq!(
            evidence["all_sources_digest"],
            crate::package::hash(&encode(&preimage))
        );
    }
    let standard = &value["standard"];
    assert_eq!(standard["bundle_digest"], rava_stdlib::BUNDLE_DIGEST);
    assert_eq!(
        standard["modules"].as_array().unwrap().len(),
        crate::standard::captured_closure(&["Rava.String".into()])
            .unwrap()
            .len()
    );
    for row in standard["modules"].as_array().unwrap() {
        let entry = crate::standard::captured_entry(row["domain"].as_str().unwrap()).unwrap();
        assert_eq!(row["source_digest"], entry.sha256);
        assert_eq!(row["dependencies"], json!(entry.dependencies));
    }
    for (digest, bytes) in lock.evidence_objects() {
        assert_eq!(digest, crate::package::hash(bytes));
        assert_eq!(
            encode(&serde_json::from_slice::<Value>(bytes).unwrap()),
            bytes
        );
    }
    let document = super::super::LockDocument::read(lock.bytes(), lock.metadata_bytes()).unwrap();
    assert!(lock.matches(&document));
}
#[test]
fn relocation_preserves_bytes_and_source_changes_require_a_new_lock() {
    let c = config();
    let p = package("/first", "42", false, c.clone());
    let e = envelope(&p);
    let old = CheckedLock::build(&p, &e, super::super::METADATA).unwrap();
    let moved = package("/moved", "42", false, c.clone());
    let e2 = envelope(&moved);
    assert_eq!(
        old.bytes(),
        CheckedLock::build(&moved, &e2, super::super::METADATA)
            .unwrap()
            .bytes()
    );
    assert!(CheckedLock::build(&moved, &e, super::super::METADATA).is_err());
    let changed = package("/first", "43", false, c);
    let e3 = envelope(&changed);
    let new = CheckedLock::build(&changed, &e3, super::super::METADATA).unwrap();
    assert_ne!(old.bytes(), new.bytes());
    assert!(
        !new.matches(&super::super::LockDocument::read(old.bytes(), old.metadata_bytes()).unwrap())
    );
    let mut tampered: Value = serde_json::from_slice(old.bytes()).unwrap();
    tampered["interface_evidence"][0]["common_interface_digest"] = json!("0".repeat(64));
    let bytes = encode(&tampered);
    assert!(!old.matches(&super::super::LockDocument::read(&bytes, bytes.len()).unwrap()));
}
#[test]
fn invalid_source_never_produces_interface_evidence() {
    let manifest = source(
        "/invalid/rava.toml",
        &format!("{HEADER}[modules]\nApp='main.rava'\n"),
    );
    let original = source(
        "/invalid/main.rava",
        "domain App\n# café 🌱\ndef main() ret Int =\n  return true\n",
    );
    let error = Package::from_immutable_inputs(
        vec![SnapshotNodeInput {
            manifest: manifest.as_ref().clone(),
            files: vec![("main.rava".into(), original.as_ref().clone())],
            local_edges: vec![],
        }],
        vec![],
        config(),
        0,
    )
    .err()
    .unwrap();
    assert_eq!(error.code, "E_TYPE");
    assert!(error.labels.iter().any(|label| {
        original
            .slice(label.span)
            .is_ok_and(|text| text.contains("true"))
    }));
    assert!(
        error
            .labels
            .iter()
            .all(|label| original.slice(label.span).is_ok() || manifest.slice(label.span).is_ok())
    );
}

mod configured;
#[test]
fn construction_admits_the_complete_peak_at_exact_remaining_capacity() {
    let p = package("/budget", "42", false, config());
    let e = envelope(&p);
    let mut low = 0;
    let mut high = super::super::METADATA;
    while low < high {
        let mid = low + (high - low) / 2;
        if CheckedLock::build(&p, &e, mid).is_ok() {
            high = mid
        } else {
            low = mid + 1
        }
    }
    let lock = CheckedLock::build(&p, &e, low).unwrap();
    assert!(CheckedLock::build(&p, &e, low - 1).is_err());
    assert!(lock.metadata_bytes() <= low);
}

struct Cache(std::path::PathBuf);
impl Cache {
    fn new() -> Self {
        use std::os::unix::fs::DirBuilderExt;
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "rava-lock-inputs-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .unwrap();
        Self(path)
    }
    fn store(&self) -> rava_host::source_files::store::InputStore {
        rava_host::source_files::store::InputStore::open(&self.0).unwrap()
    }
    fn empty(&self) -> bool {
        ["objects/sha256", "indexes"].iter().all(|path| {
            std::fs::read_dir(self.0.join(path))
                .unwrap()
                .next()
                .is_none()
        })
    }
}
impl Drop for Cache {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn retained_closure_contains_originals_normalized_inputs_indexes_and_tool_preimages() {
    use rava_host::source_files::store::ObjectClass;
    let cache = Cache::new();
    let store = cache.store();
    let package = package("/removed-lock-inputs", "42", true, config());
    let envelope = envelope(&package);
    let lock =
        CheckedLock::build_and_retain(&package, &envelope, &store, super::super::METADATA).unwrap();
    let assert_input = |class, digest: &str, bytes: &[u8]| {
        let input = store.read_bounded(class, digest, bytes.len()).unwrap();
        assert_eq!(input.bytes(), bytes);
    };
    for node in envelope.source_graph().discovery().nodes() {
        let bytes = node.manifest_source().text().as_bytes();
        assert_input(ObjectClass::Object, &crate::package::hash(bytes), bytes);
        for source in node.files() {
            assert_input(
                ObjectClass::Object,
                source.digest().as_str(),
                source.source().text().as_bytes(),
            );
        }
    }
    for node in envelope.source_graph().normalized_nodes() {
        assert_input(
            ObjectClass::Object,
            node.manifest_digest().as_str(),
            node.manifest_bytes(),
        );
    }
    for content in envelope.source_graph().content().contents() {
        let rava_source::package_identity::InstanceContent::Local {
            canonical_content, ..
        } = content
        else {
            panic!("local")
        };
        assert_input(
            ObjectClass::Object,
            &crate::package::hash(canonical_content),
            canonical_content,
        );
    }
    assert_input(
        ObjectClass::Object,
        envelope.request_digest().as_str(),
        envelope.request_bytes(),
    );
    for class in [ObjectClass::Object, ObjectClass::Index] {
        assert_input(
            class,
            envelope.graph_digest().as_str(),
            envelope.graph_identity_bytes(),
        );
    }
    let configuration = envelope.configuration();
    assert_input(
        ObjectClass::Object,
        configuration.digest().as_str(),
        configuration.canonical_bytes(),
    );
    let catalog = configuration.catalog();
    assert_input(
        ObjectClass::Object,
        catalog.digest().as_str(),
        catalog.canonical_bytes(),
    );
    for object in &catalog.record().objects {
        assert_input(
            ObjectClass::Object,
            object.digest.as_str(),
            catalog.object_bytes(&object.digest).unwrap(),
        );
    }
    for unit in package
        .modules
        .values()
        .filter(|unit| matches!(unit.owner(), ModuleIdentity::Standard { .. }))
    {
        let bytes = unit.source.text().as_bytes();
        assert_input(ObjectClass::Object, &crate::package::hash(bytes), bytes);
    }
    for (digest, bytes) in lock.evidence_objects() {
        assert_input(ObjectClass::Object, digest, bytes);
    }
    for evidence in &lock.evidence {
        assert_input(
            ObjectClass::Index,
            evidence.source_digest.as_str(),
            &evidence.source,
        );
    }
    assert_input(
        ObjectClass::Object,
        &crate::package::hash(lock.bytes()),
        lock.bytes(),
    );
    let repeated =
        CheckedLock::build_and_retain(&package, &envelope, &store, super::super::METADATA).unwrap();
    assert_eq!(lock.bytes(), repeated.bytes());
    let digest = envelope.request_digest().as_str();
    let path = cache.0.join("objects/sha256").join(digest);
    std::fs::write(&path, b"corrupt").unwrap();
    let errors = CheckedLock::build_and_retain(&package, &envelope, &store, super::super::METADATA)
        .err()
        .unwrap();
    assert_eq!(errors[0].code, "E_LOCK");
    assert_eq!(
        errors[0].labels[0].span,
        package.manifest_source.span(0..0).unwrap()
    );
    assert_eq!(std::fs::read(path).unwrap(), b"corrupt");
}
#[test]
fn retention_admits_exact_shared_metadata_before_any_object_publication() {
    let cache = Cache::new();
    let store = cache.store();
    let p = package("/retention-budget", "42", false, config());
    let e = envelope(&p);
    let mut low = 0;
    let mut high = super::super::METADATA;
    while low < high {
        let mid = low + (high - low) / 2;
        if CheckedLock::build(&p, &e, mid).is_ok() {
            high = mid
        } else {
            low = mid + 1
        }
    }
    let exact = low + store.publication_metadata_bytes();
    assert!(CheckedLock::build_and_retain(&p, &e, &store, exact - 1).is_err());
    assert!(cache.empty());
    let error = package_result(
        "/retention-invalid",
        "true",
        false,
        p.configuration().unwrap().clone(),
    )
    .err()
    .unwrap();
    assert_eq!(error.code, "E_TYPE");
    let foreign = package(
        "/retention-foreign",
        "43",
        false,
        p.configuration().unwrap().clone(),
    );
    assert!(CheckedLock::build_and_retain(&foreign, &e, &store, super::super::METADATA).is_err());
    assert!(cache.empty());
    CheckedLock::build_and_retain(&p, &e, &store, exact).unwrap();
    assert!(!cache.empty());
}
