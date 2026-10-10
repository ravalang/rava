use super::*;
fn checked() -> CheckedMetadata {
    CheckedMetadata {
        identity: MetadataIdentity::ProjectV1,
        view: View::Local,
        inputs: Inputs {
            toolchain: Toolchain {
                version: "fixture".into(),
                compiler_digest: "a".repeat(64),
                catalog_digest: "b".repeat(64),
            },
            language_profile: "profile".into(),
            configuration_digest: "c".repeat(64),
            modules: vec![ModuleInput {
                module: ModuleIdentity::Project {
                    domain: "Sample".into(),
                },
                source_digest: "d".repeat(64),
                interface_digest: "e".repeat(64),
            }],
        },
        sources: vec![],
        declarations: vec![],
        named_contracts: BTreeMap::new(),
        requires_schema3: false,
        key_associations: vec![],
    }
}
#[test]
fn canonical_inputs_preserve_version_one_and_three_preimages() {
    let checked = checked();
    let old = serde_json::json!({"toolchain":checked.inputs.toolchain,"language_profile":checked.inputs.language_profile,"configuration_digest":checked.inputs.configuration_digest,"modules":[{"module":{"origin":"project","domain":"Sample"},"source_digest":"d".repeat(64),"interface_digest":"e".repeat(64)}]});
    let v1 = canonical_inputs(&checked, 1).unwrap();
    assert_eq!(v1.document(), &old);
    assert_eq!(v1.bytes(), canonical_json(&old, MAX_EXPORT_BYTES).unwrap());
    assert_eq!(
        v1.snapshot(),
        "4d9e1b9c9b947b2f37587c80f85d6e17b9175e986e8aebf55270d49c4efbd471"
    );
    let mut old3 = old;
    old3["identity_profile"] = Value::String("project-v1".into());
    old3["package_graph"] = Value::Null;
    let v3 = canonical_inputs(&checked, 3).unwrap();
    assert_eq!(v3.document(), &old3);
    assert_eq!(v3.bytes(), canonical_json(&old3, MAX_EXPORT_BYTES).unwrap());
    assert_eq!(
        v3.snapshot(),
        "c5953bda19629cc1782ef27bda61ba977f63f16484c268f949e7e2a0a29a6cd8"
    );
}
#[test]
fn canonical_inputs_sort_modules_reject_duplicates_and_preserve_view_independence() {
    let mut checked = checked();
    let mut another = checked.inputs.modules[0].clone();
    another.module = ModuleIdentity::Project {
        domain: "Before".into(),
    };
    checked.inputs.modules.push(another);
    let expected = canonical_inputs(&checked, 3).unwrap();
    checked.inputs.modules.reverse();
    checked.view = View::Public;
    assert_eq!(
        canonical_inputs(&checked, 3).unwrap().bytes(),
        expected.bytes()
    );
    checked
        .inputs
        .modules
        .push(checked.inputs.modules[0].clone());
    assert!(canonical_inputs(&checked, 3).is_err());
}
#[test]
fn canonical_inputs_require_explicit_compatible_schema_and_null_standalone_graph() {
    let mut checked = checked();
    assert!(canonical_inputs(&checked, 2).is_err());
    checked.requires_schema3 = true;
    assert!(canonical_inputs(&checked, 1).is_err());
    checked.requires_schema3 = false;
    checked.identity = MetadataIdentity::ResolvedV2(None);
    checked.inputs.modules[0].module = ModuleIdentity::Standalone {
        domain: Some("Sample".into()),
    };
    assert!(canonical_inputs(&checked, 1).is_err());
    let v3 = canonical_inputs(&checked, 3).unwrap();
    assert_eq!(v3.document()["identity_profile"], "resolved-v2");
    assert!(v3.document()["package_graph"].is_null());
}
#[test]
fn canonical_inputs_admission_is_exact_and_counts_retained_spare_capacity() {
    let checked = checked();
    let mut low = 0;
    let mut high = MAX_METADATA;
    while low < high {
        let middle = low + (high - low) / 2;
        if project(&checked, 3, middle).is_ok() {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    assert!(project(&checked, 3, low).is_ok());
    assert!(project(&checked, 3, low - 1).is_err());
    let mut spare = checked;
    spare.inputs.modules.reserve_exact(1000);
    assert!(project(&spare, 3, low).is_err());
}
#[test]
fn borrowed_decode_accounting_bounds_unicode_arrays_and_nested_objects() {
    for value in [
        serde_json::json!({"text":"é😀\r\n", "array":[null,true,17,-9]}),
        serde_json::json!([]),
    ] {
        let bytes = canonical_json(&value, MAX_EXPORT_BYTES).unwrap();
        let needed = storage::decoded(&bytes, MAX_METADATA).unwrap();
        assert!(needed >= projected_json_storage(&value, MAX_METADATA).unwrap());
        assert_eq!(storage::decoded(&bytes, needed).unwrap(), needed);
        assert!(storage::decoded(&bytes, needed - 1).is_err());
    }
}

use crate::configuration_fixture;
fn source(name: &str, text: &str) -> SourceSnapshot {
    rava_source::SourceStore::default()
        .add(name, text.as_bytes(), rava_source::SourceLimit::default())
        .unwrap()
        .as_ref()
        .clone()
}
#[test]
fn configured_package_inputs_keep_selected_catalog_graph_and_root_roles() {
    use crate::package::{Package, local::snapshots::SnapshotNodeInput};
    let configuration = Arc::new(configuration_fixture::configuration(digest));
    let project = "[project]\nname='input fixture'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
    let root = format!(
        "{project}[modules]\nApp='app.rava'\n[dependencies.Library]\npath='../library/rava.toml'\n"
    );
    let dependency = format!(
        "{project}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='library.rava'\n"
    );
    let package = Package::from_immutable_inputs(vec![
        SnapshotNodeInput { manifest: source("/unavailable/app/rava.toml", &root), files: vec![("app.rava".into(), source("/unavailable/app/app.rava", "domain App\nimport Library.Library as Library\ndef main() ret Int =\n  return call Library.answer()\n"))], local_edges: vec![("Library".into(), 1)] },
        SnapshotNodeInput { manifest: source("/unavailable/library/rava.toml", &dependency), files: vec![("library.rava".into(), source("/unavailable/library/library.rava", "domain Library\npublic def answer() ret Int =\n  return 42\n"))], local_edges: vec![] },
    ], vec![], configuration.clone(), 0).unwrap();
    let local = checked_package(&package, View::Local).unwrap();
    assert_eq!(
        local.inputs.configuration_digest,
        configuration.digest().as_str()
    );
    assert_eq!(
        local.inputs.toolchain.catalog_digest,
        rava_stdlib::CORE_CATALOG_DIGEST
    );
    assert_ne!(
        local.inputs.toolchain.catalog_digest,
        configuration.catalog().digest().as_str()
    );
    let projected = canonical_inputs(&local, 3).unwrap();
    let graph = package.resolved_sources().unwrap();
    assert_eq!(
        canonical_json(&projected.document()["package_graph"], MAX_EXPORT_BYTES).unwrap(),
        graph.instances().wire_bytes(MAX_EXPORT_BYTES).unwrap()
    );
    let modules = projected.document()["modules"].as_array().unwrap();
    assert_eq!(modules.len(), 2);
    assert_eq!(modules[0]["module"]["origin"], "project");
    assert_eq!(
        modules[0]["module"]["instance"],
        graph.instances().root().as_str()
    );
    assert_eq!(modules[1]["module"]["origin"], "local");
    let public = checked_package(&package, View::Public).unwrap();
    assert_eq!(
        canonical_inputs(&public, 3).unwrap().bytes(),
        projected.bytes()
    );
    assert!(canonical_inputs(&local, 1).is_err());
}
#[test]
fn configured_standalone_metadata_uses_selected_configuration_and_null_graph() {
    let configuration = Arc::new(configuration_fixture::configuration(digest));
    let package = crate::package::Package::from_immutable_standalone(
        Arc::new(source(
            "/unavailable/standalone.rava",
            "def main() ret Int =\n  return 42\n",
        )),
        None,
        vec![],
        configuration.clone(),
        0,
    )
    .unwrap();
    let checked = checked_package(&package, View::Local).unwrap();
    assert_eq!(
        checked.inputs.configuration_digest,
        configuration.digest().as_str()
    );
    let inputs = canonical_inputs(&checked, 3).unwrap();
    assert_eq!(inputs.document()["identity_profile"], "resolved-v2");
    assert!(inputs.document()["package_graph"].is_null());
    assert!(inputs.document()["modules"][0]["module"]["domain"].is_null());
}

#[test]
fn canonical_inputs_use_complete_retained_allowance_and_release_the_preimage() {
    let checked = checked();
    let ordinary = canonical_inputs(&checked, 3).unwrap();
    let mut low = 0;
    let mut high = MAX_METADATA;
    while low < high {
        let middle = low + (high - low) / 2;
        if canonical_inputs_with_retained(&checked, 3, MAX_METADATA - middle).is_ok() {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    let admitted = canonical_inputs_with_retained(&checked, 3, MAX_METADATA - low).unwrap();
    assert_eq!(admitted.inputs().bytes(), ordinary.bytes());
    assert!(admitted.metadata_bytes() < low);
    assert!(canonical_inputs_with_retained(&checked, 3, MAX_METADATA - low + 1).is_err());
    let retained = admitted.metadata_bytes();
    let preimage = admitted.inputs().bytes.capacity();
    let (document, snapshot, after) = admitted.into_document_parts();
    assert_eq!(document, *ordinary.document());
    assert_eq!(snapshot, ordinary.snapshot());
    assert_eq!(after, retained - preimage);
    assert!(after >= projected_json_storage(&document, MAX_METADATA).unwrap());
    assert!(canonical_inputs_with_retained(&checked, 3, MAX_METADATA + 1).is_err());
}
