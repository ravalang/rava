use super::*;
use crate::configuration_fixture;
use serde_json::{Value as Json, json};
fn configuration() -> rava_source::configuration::CheckedConfiguration {
    configuration_fixture::configuration(crate::package::hash)
}
fn record(configuration: &rava_source::configuration::CheckedConfiguration) -> Json {
    let digest = "0".repeat(64);
    json!({
        "schema":"rava.lock", "version":3,
        "configuration":serde_json::from_slice::<Json>(configuration.canonical_bytes()).unwrap(),
        "configuration_digest":configuration.digest().as_str(),
        "graph":{
            "schema":"rava.resolved-graph","version":1,"request_digest":digest,
            "root":digest,"instances":[{"dependencies":[],"digest":digest,
                "kind":"local","local_content_digest":digest,"semantic_context":{
                    "language_profile":rava_stdlib::LANGUAGE_PROFILE,"standard_bundle_digest":null}}],
            "modules":[{"domain":"App","owner":{"kind":"local","instance":digest}}],
            "publications":[],"source_observations":[],"standard_requirements":[],
            "selected_build_configuration_digest":configuration.digest().as_str()},
        "sources":[{"instance":digest,"manifest_digest":digest,"files":[
            {"path":"z.rava","length":1,"digest":digest},
            {"path":"é.rava","length":1,"digest":digest}],"generated":[]}],
        "selected_modules":[{"module":{"domain":"App","owner":{"kind":"local","instance":digest}},
            "path":"z.rava","source_digest":digest}],
        "standard":null,"native":[],"observations":[],"interface_evidence":[]})
}
fn encode(value: &Json) -> Vec<u8> {
    rava_source::canonical::encode(value, MAXIMUM).unwrap()
}
#[test]
fn retains_original_subtree_bytes_and_exact_configuration() {
    let configuration = configuration();
    let record = record(&configuration);
    let bytes = encode(&record);
    let lock = LockDocument::read(&bytes, bytes.len()).unwrap();
    assert!(lock.matches_configuration(&configuration));
    let subtree = lock.root().field("graph").unwrap().canonical_bytes();
    let graph = encode(&record["graph"]);
    assert_eq!(subtree, &graph[..graph.len() - 1]);
    assert!(subtree.as_ptr() >= bytes.as_ptr());
    assert!(subtree.as_ptr() < allocation_end(&bytes));
    assert!(lock.metadata_bytes() > bytes.len());
}
fn allocation_end(bytes: &[u8]) -> *const u8 {
    // Raw-pointer comparison is safe and requires no pointer dereference.
    bytes.as_ptr().wrapping_add(bytes.len())
}
#[test]
fn closed_records_reject_unknown_fields_at_every_layer() {
    let configuration = configuration();
    let initial = record(&configuration);
    for pointer in [
        "",
        "/configuration",
        "/configuration/toolchain",
        "/graph",
        "/graph/instances/0",
        "/graph/instances/0/semantic_context",
        "/graph/modules/0",
        "/graph/modules/0/owner",
        "/sources/0",
        "/sources/0/files/0",
        "/selected_modules/0",
        "/selected_modules/0/module",
        "/selected_modules/0/module/owner",
    ] {
        let mut record = initial.clone();
        record
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unexpected".into(), json!(true));
        let bytes = encode(&record);
        assert!(
            LockDocument::read(&bytes, bytes.len()).is_err(),
            "{pointer}"
        );
    }
}
#[test]
fn canonical_versions_order_paths_and_duplicate_fields_are_checked() {
    let configuration = configuration();
    let initial = record(&configuration);
    for (pointer, value) in [
        ("/version", json!(2)),
        ("/configuration/version", json!(2)),
        ("/configuration/engines", json!(["reference", "native"])),
        ("/configuration/host_build_profile", json!("unqualified")),
        ("/graph/version", json!(2)),
        (
            "/graph/selected_build_configuration_digest",
            json!("1".repeat(64)),
        ),
        ("/sources/0/files/0/path", json!("../escape")),
        ("/sources/0/files/1/path", json!("a.rava")),
        ("/sources/0/manifest_digest", json!("ABC")),
        ("/native", json!([{}])),
        ("/observations", json!([{}])),
        ("/graph/instances/0/kind", json!("published")),
    ] {
        let mut record = initial.clone();
        *record.pointer_mut(pointer).unwrap() = value;
        let bytes = encode(&record);
        assert!(
            LockDocument::read(&bytes, bytes.len()).is_err(),
            "{pointer}"
        );
    }
    let bytes = encode(&initial);
    let duplicate = String::from_utf8(bytes.clone())
        .unwrap()
        .replace("\"version\":3", "\"version\":3,\"version\":3");
    assert!(LockDocument::read(duplicate.as_bytes(), duplicate.len()).is_err());
    assert!(LockDocument::read(&bytes[..bytes.len() - 1], bytes.len()).is_err());
    let mut spaced = bytes.clone();
    spaced.insert(1, b' ');
    assert!(LockDocument::read(&spaced, spaced.len()).is_err());
}
#[test]
fn index_and_decoded_scratch_share_the_exact_remaining_allowance() {
    let configuration = configuration();
    let bytes = encode(&record(&configuration));
    let mut low = 0;
    let mut high = METADATA;
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        if LockDocument::read(&bytes, middle).is_ok() {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    assert!(LockDocument::read(&bytes, low).is_ok());
    assert!(LockDocument::read(&bytes, low + 1).is_err());
    assert!(LockDocument::read(&bytes, METADATA).is_err());
    let huge = vec![b' '; MAXIMUM + 1];
    assert!(LockDocument::read(&huge, huge.len()).is_err());
}

#[test]
fn admits_the_actual_graph_producer_module_identity_record() {
    use crate::package::{
        Package,
        local::{envelope::LocalSelection, snapshots::SnapshotNodeInput},
    };
    use rava_source::{SourceLimit, SourceStore};
    use std::sync::Arc;
    let configuration = Arc::new(configuration());
    let source = |name, text: &str| {
        SourceStore::default()
            .add(name, text.as_bytes(), SourceLimit::default())
            .unwrap()
            .as_ref()
            .clone()
    };
    let package = Package::from_immutable_inputs(vec![SnapshotNodeInput {
        manifest: source("/lock/rava.toml", "[project]\nname='lock'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[modules]\nApp='main.rava'\n[grants]\n"),
        files: vec![("main.rava".into(), source("/lock/main.rava", "domain App\ndef main() ret Int =\n  return 42\n"))],
        local_edges: vec![],
    }], vec![], configuration.clone(), 0).unwrap();
    let graph = LocalSelection::begin(&configuration, None)
        .unwrap()
        .finish(package.resolved_sources().unwrap(), METADATA)
        .unwrap();
    let mut lock = record(&configuration);
    lock["graph"] = serde_json::from_slice(graph.graph_bytes()).unwrap();
    lock["selected_modules"][0]["module"] = lock["graph"]["modules"][0].clone();
    let bytes = encode(&lock);
    assert!(
        LockDocument::read(&bytes, bytes.len())
            .unwrap()
            .matches_configuration(&configuration)
    );
}
