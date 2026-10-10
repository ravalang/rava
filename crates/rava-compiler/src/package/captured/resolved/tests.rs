use super::*;
use crate::configuration_fixture;
use local::snapshots::SnapshotNodeInput;
use rava_source::{SourceLimit, SourceStore};
fn configuration() -> Arc<CheckedConfiguration> {
    Arc::new(configuration_fixture::configuration(hash))
}
fn source(name: &str, text: &str) -> SourceSnapshot {
    SourceStore::default()
        .add(
            name,
            text.as_bytes(),
            SourceLimit {
                max_bytes: MAX_METADATA,
            },
        )
        .unwrap()
        .as_ref()
        .clone()
}
fn package(configuration: Arc<CheckedConfiguration>) -> Package {
    let prefix = "[project]\nname='capture fixture'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
    let root = format!(
        "{prefix}[modules]\nApp='main.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n"
    );
    let leaf = format!(
        "{prefix}[package]\nname='shared'\nversion='1.0.0'\nexports=['Shared']\n[modules]\nShared='main.rava'\n"
    );
    let shared = "# Café 😀\r\ndomain Shared\r\npublic def answer() ret Int =\r\n  return 42\r\n";
    Package::from_immutable_inputs(vec![
        SnapshotNodeInput{manifest:source("/captured-only/app/rava.toml",&root),files:vec![("main.rava".into(),source("/captured-only/app/main.rava","domain App\nimport Left.Shared as First\nimport Right.Shared as Second\ndef main() ret Int =\n  return call First.answer()\n"))],local_edges:vec![("Left".into(),1),("Right".into(),2)]},
        SnapshotNodeInput{manifest:source("/captured-only/left/rava.toml",&leaf),files:vec![("main.rava".into(),source("/captured-only/left/main.rava",shared))],local_edges:vec![]},
        SnapshotNodeInput{manifest:source("/captured-only/right/rava.toml",&leaf),files:vec![("main.rava".into(),source("/captured-only/right/main.rava",shared))],local_edges:vec![]},
    ],vec![],configuration,0).unwrap()
}
#[test]
fn resolved_capture_restores_equal_physical_copies_without_source_files() {
    let configuration = configuration();
    let package = package(configuration.clone());
    package.compile(None).unwrap();
    let capture = package.capture_resolved().unwrap();
    let bytes = capture.encode(&configuration).unwrap();
    let capture = Capture2::decode(&bytes, &configuration, 0).unwrap();
    let restored = capture.restore(configuration.clone()).unwrap();
    assert!(Arc::ptr_eq(
        restored.package().configuration().unwrap(),
        &configuration
    ));
    restored.package().compile(None).unwrap();
    assert_eq!(restored.sources().len(), 6);
    for row in restored.sources() {
        let original = &capture.sources[row.id()];
        assert_eq!(
            row.original(),
            (original.original.file, original.original.revision)
        );
        assert_ne!(row.snapshot().file().number(), row.original().0);
        assert_eq!(row.snapshot().name(), original.name);
        assert_eq!(row.snapshot().text(), original.text);
    }
    let before = package.resolved_sources().unwrap();
    let after = restored.package().resolved_sources().unwrap();
    assert_eq!(
        before.instances().wire_bytes(MAX_METADATA).unwrap(),
        after.instances().wire_bytes(MAX_METADATA).unwrap()
    );
    let left = after
        .sources()
        .iter()
        .find(|row| row.snapshot().name().contains("/left/"))
        .unwrap();
    let right = after
        .sources()
        .iter()
        .find(|row| row.snapshot().name().contains("/right/"))
        .unwrap();
    assert_eq!(left.module(), right.module());
    assert_ne!(left.snapshot().file(), right.snapshot().file());
    assert_eq!(left.snapshot().text(), right.snapshot().text());
}
#[test]
fn resolved_capture_rejects_changed_node_graph_original_and_configuration() {
    let configuration = configuration();
    let package = package(configuration.clone());
    let capture = package.capture_resolved().unwrap();
    let value = serde_json::to_value(&capture).unwrap();
    let mut variants = Vec::new();
    let mut changed = value.clone();
    changed["project"]["root"] = serde_json::json!(1);
    variants.push(changed);
    let mut changed = value.clone();
    changed["project"]["nodes"][1]["instance"] = serde_json::json!("a".repeat(64));
    variants.push(changed);
    let mut changed = value.clone();
    changed["project"]["graph"] = serde_json::json!("{}\n");
    variants.push(changed);
    let mut changed = value.clone();
    changed["sources"][1]["original"] = changed["sources"][0]["original"].clone();
    variants.push(changed);
    let mut changed = value.clone();
    changed["configuration"]["canonical"] = serde_json::json!("{}\n");
    variants.push(changed);
    let mut changed = value.clone();
    changed["project"]["edges"][0]["to"] = serde_json::json!(0);
    variants.push(changed);
    for changed in variants {
        let capture: Capture2 = serde_json::from_value(changed).unwrap();
        assert!(capture.restore(configuration.clone()).is_err());
    }
    let mut changed = value;
    changed["project"]
        .as_object_mut()
        .unwrap()
        .insert("unknown".into(), serde_json::json!(true));
    assert!(serde_json::from_value::<Capture2>(changed).is_err());
}
#[test]
fn configured_standalone_capture_has_explicit_null_graph_and_fresh_original() {
    let configuration = configuration();
    let source = Arc::new(source(
        "/captured-only/standalone.rava",
        "# Café\r\ndef main() ret Int =\r\n  return 42\r\n",
    ));
    let package =
        Package::from_immutable_standalone(source.clone(), None, vec![], configuration.clone(), 0)
            .unwrap();
    let capture = package.capture_resolved().unwrap();
    let value = serde_json::to_value(&capture).unwrap();
    assert!(value["project"].is_null());
    assert!(value["standalone"]["domain"].is_null());
    let restored = capture.restore(configuration).unwrap();
    assert!(restored.package().resolved_sources().is_none());
    assert_eq!(restored.sources().len(), 1);
    assert_ne!(restored.sources()[0].snapshot().file(), source.file());
    restored.package().compile(None).unwrap();
}

#[test]
fn capture_admission_includes_retained_configuration_before_index_allocation() {
    let configuration = configuration();
    let package = package(configuration.clone());
    let capture = package.capture_resolved().unwrap();
    let peak = capture.admit(&configuration, 0).unwrap().peak_metadata;
    assert_eq!(
        capture
            .admit(&configuration, MAX_METADATA - peak)
            .unwrap()
            .peak_metadata,
        peak
    );
    assert!(
        capture
            .admit(&configuration, MAX_METADATA - peak + 1)
            .is_err()
    );
    assert!(capture.admit(&configuration, MAX_METADATA).is_err());
}

#[test]
fn restoration_admits_worker_retention_and_preserves_root_original_join() {
    let configuration = configuration();
    let package = package(configuration.clone());
    let capture = package.capture_resolved().unwrap();
    let original = &capture.sources[capture.project.as_ref().unwrap().nodes[0].manifest];
    assert_eq!(
        capture.root_manifest_original(),
        Some((original.original.file, original.original.revision))
    );
    assert_eq!(capture.root_path_bytes(), capture.root.as_slice());
    assert!(
        capture
            .restore_with_retained(configuration.clone(), MAX_METADATA)
            .is_err()
    );
    let restored = capture
        .restore_with_retained(configuration.clone(), 4096)
        .unwrap();
    assert!(restored.metadata_bytes() > 4096);
    let without = capture.restore(configuration).unwrap();
    assert_eq!(restored.metadata_bytes(), without.metadata_bytes() + 4096);
}
