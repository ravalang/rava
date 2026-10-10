use super::*;
use serde_json::{Value as Json, json};
use std::{
    fs,
    os::unix::fs::symlink,
    sync::atomic::{AtomicU64, Ordering},
};

fn record() -> Json {
    json!({
        "schema": "rava.host-selection", "version": 1,
        "catalog": "a".repeat(64), "catalog_file": "/host/catalog.json",
        "bindings_file": "/host/local-bindings.json", "input_store": "/host/inputs",
        "target": "aarch64-apple-darwin", "profile": "development",
        "approved": [{"target": "aarch64-apple-darwin", "profile": "development", "qualification": "b".repeat(64)}]
    })
}
fn encode(value: &Json) -> Vec<u8> {
    rava_source::canonical::encode(value, MAX_BYTES * 2).unwrap()
}
fn read(value: &Json) -> Result<HostSelection, LoadError> {
    HostSelection::read(&encode(value), MAX_CONFIGURATION_BYTES)
}

#[test]
fn one_explicit_selection_preserves_approval_locations_and_actual_capacity() {
    let bytes = encode(&record());
    let selected = HostSelection::read(&bytes, MAX_CONFIGURATION_BYTES).unwrap();
    assert_eq!(
        selected.approval().catalog_digest().as_str(),
        "a".repeat(64)
    );
    assert_eq!(selected.catalog_file(), Path::new("/host/catalog.json"));
    assert_eq!(selected.input_store(), Path::new("/host/inputs"));
    assert_eq!(selected.target(), "aarch64-apple-darwin");
    assert_eq!(selected.profile(), BuildProfile::Development);
    let owned = size_of::<HostSelection>() + selected.approval.metadata_bytes()
        - size_of::<HostCatalogSelection>()
        + selected.catalog_file.capacity()
        + selected.bindings_file.capacity()
        + selected.input_store.capacity()
        + selected.target.capacity();
    assert_eq!(selected.metadata_bytes(), owned);
    let peak = selected.peak_metadata_bytes();
    assert!(peak > owned);
    assert_eq!(
        HostSelection::read(&bytes, peak).unwrap().metadata_bytes(),
        owned
    );
    assert!(
        matches!(HostSelection::read(&bytes, peak - 1), Err(LoadError::Configuration(error)) if error.kind == ConfigurationErrorKind::Limit)
    );
}

#[test]
fn malformed_unapproved_duplicate_and_unsafe_host_selections_are_rejected() {
    for (name, value) in [
        ("schema", json!("other")),
        ("version", json!(2)),
        ("extra", json!(false)),
        ("catalog", json!("A".repeat(64))),
        ("approved", json!([])),
        ("target", json!("x86_64-unknown-linux-gnu")),
        ("profile", json!("release")),
        ("catalog_file", json!("relative/catalog.json")),
        ("bindings_file", json!("/host/../bindings.json")),
        ("input_store", json!("/host//cache")),
        ("input_store", json!("/host/./cache")),
        ("input_store", json!("/host/ca\\che")),
        ("input_store", json!("/host/ca\u{0000}che")),
    ] {
        let mut value_record = record();
        value_record[name] = value;
        assert!(read(&value_record).is_err(), "{name}: {value_record}");
    }
    let mut duplicate = record();
    let row = duplicate["approved"][0].clone();
    duplicate["approved"]
        .as_array_mut()
        .unwrap()
        .push(row.clone());
    assert!(read(&duplicate).is_err());
    duplicate["approved"] = json!([row.clone(), row.clone(), row.clone(), row.clone(), row]);
    assert!(read(&duplicate).is_err());
    let text = String::from_utf8(encode(&record())).unwrap();
    let repeated = text.replacen("{", "{\"approved\":[],", 1);
    assert!(HostSelection::read(repeated.as_bytes(), MAX_CONFIGURATION_BYTES).is_err());
    assert!(HostSelection::read(&vec![b' '; MAX_BYTES + 1], MAX_CONFIGURATION_BYTES).is_err());
}

#[test]
fn file_selection_refuses_symlinks_and_preserves_the_original_record() {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let directory = std::env::temp_dir().join(format!(
        "rava-host-selection-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&directory).unwrap();
    let directory = fs::canonicalize(directory).unwrap();
    let bytes = encode(&record());
    let path = directory.join("selection.json");
    fs::write(&path, &bytes).unwrap();
    assert_eq!(
        HostSelection::load(&path, MAX_CONFIGURATION_BYTES)
            .unwrap()
            .target(),
        "aarch64-apple-darwin"
    );
    let link = directory.join("linked.json");
    symlink(&path, &link).unwrap();
    assert!(HostSelection::load(&link, MAX_CONFIGURATION_BYTES).is_err());
    let parent = directory.join("alias");
    symlink(&directory, &parent).unwrap();
    assert!(HostSelection::load(&parent.join("selection.json"), MAX_CONFIGURATION_BYTES).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    fs::remove_dir_all(directory).unwrap();
}
