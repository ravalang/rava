//! Included explicitly by compiler/tooling test modules. Catalog approval and
//! artifact/tool payloads here are fixtures; semantic bytes are the caller's
//! compiled release preimages. This file has no production module export.
use rava_source::{
    configuration::{
        ApprovedCatalogRow, BuildProfile, CatalogAllowance, CatalogInput, CheckedConfiguration,
        CheckedToolchainCatalog, CompilerIdentity, ConfigurationSelection, HostCatalogSelection,
        InventoryInput, MAX_CATALOG_BYTES, MAX_CONFIGURATION_BYTES, MAX_INVENTORY_BYTES,
        ObjectKind,
    },
    package_identity::Digest,
};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

struct Object {
    digest: String,
    kind: ObjectKind,
    value: Option<Value>,
    bytes: Vec<u8>,
}
fn encoded(value: &Value) -> Vec<u8> {
    rava_source::canonical::encode(value, MAX_INVENTORY_BYTES).unwrap()
}
fn replace(value: &mut Value, before: &str, after: &str) {
    match value {
        Value::String(value) if value == before => *value = after.into(),
        Value::Array(values) => {
            for value in values {
                replace(value, before, after);
            }
        }
        Value::Object(values) => {
            for value in values.values_mut() {
                replace(value, before, after);
            }
        }
        _ => {}
    }
}
fn kind(value: &str) -> ObjectKind {
    match value {
        "semantic-sources" => ObjectKind::SemanticSources,
        "private-bridge" => ObjectKind::PrivateBridge,
        "standard-catalog" => ObjectKind::StandardCatalog,
        "artifact" => ObjectKind::Artifact,
        "native-tool" => ObjectKind::NativeTool,
        "tool-data" => ObjectKind::ToolData,
        "target-image" => ObjectKind::TargetImage,
        "profile-settings" => ObjectKind::ProfileSettings,
        "qualification" => ObjectKind::Qualification,
        "evidence" => ObjectKind::Evidence,
        other => panic!("unknown fixture kind {other}"),
    }
}

pub fn catalog(hash: impl Fn(&[u8]) -> String) -> Arc<CheckedToolchainCatalog> {
    catalog_with_compiler(hash, rava_stdlib::COMPILER_IDENTITY_BYTES)
}

pub fn catalog_with_compiler(
    hash: impl Fn(&[u8]) -> String,
    compiler_bytes: &[u8],
) -> Arc<CheckedToolchainCatalog> {
    catalog_with(
        hash,
        compiler_bytes,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/configuration"),
    )
}

/// A real publication's catalog (catalog.json and objects/, such as the macOS
/// qualification's) with its compiler identities rebased on this build, every
/// dependent digest converged. Its native tools are this host's. Only the
/// native command tests use it.
#[allow(dead_code)]
pub fn catalog_from_publication(
    hash: impl Fn(&[u8]) -> String,
    publication: &Path,
) -> Arc<CheckedToolchainCatalog> {
    catalog_with(hash, rava_stdlib::COMPILER_IDENTITY_BYTES, publication)
}

fn catalog_with(
    hash: impl Fn(&[u8]) -> String,
    compiler_bytes: &[u8],
    root: &Path,
) -> Arc<CheckedToolchainCatalog> {
    let mut header: Value =
        serde_json::from_slice(&std::fs::read(root.join("catalog.json")).unwrap()).unwrap();
    let mut objects: Vec<Object> = header["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let digest = row["digest"].as_str().unwrap().to_owned();
            let bytes = std::fs::read(root.join("objects").join(&digest)).unwrap();
            Object {
                digest,
                kind: kind(row["kind"].as_str().unwrap()),
                value: serde_json::from_slice(&bytes).ok(),
                bytes,
            }
        })
        .collect();
    let version = header["release_version"].as_str().unwrap().to_owned();
    let language = header["language_profile"].as_str().unwrap().to_owned();
    // Rebase fixture headers before inserting the exact compiled preimages.
    // Rewriting arbitrary strings inside a compiled preimage would change it.
    for value in
        std::iter::once(&mut header).chain(objects.iter_mut().filter_map(|o| o.value.as_mut()))
    {
        replace(value, &version, rava_stdlib::TOOLCHAIN_VERSION);
        replace(value, &language, rava_stdlib::LANGUAGE_PROFILE);
    }
    for (field, bytes) in [
        ("compiler", compiler_bytes),
        ("core_catalog", rava_stdlib::CORE_CATALOG_IDENTITY_BYTES),
        ("private_bridge", rava_stdlib::BRIDGE_BYTES),
        (
            "expected_standard_bundle_digest",
            rava_stdlib::CATALOG_BYTES,
        ),
    ] {
        let previous = header[field].as_str().unwrap().to_owned();
        let object = objects.iter_mut().find(|o| o.digest == previous).unwrap();
        object.value = Some(serde_json::from_slice(bytes).unwrap());
        object.bytes = bytes.to_vec();
        let next = hash(bytes);
        object.digest = next.clone();
        replace(&mut header, &previous, &next);
        for object in &mut objects {
            if let Some(value) = &mut object.value {
                replace(value, &previous, &next);
            }
        }
    }
    let mut settled = false;
    for _ in 0..64 {
        for row in header["rows"].as_array().unwrap().clone() {
            let digest = hash(&encoded(&row["toolchain"]));
            let object = objects
                .iter_mut()
                .find(|o| o.digest == row["qualification"].as_str().unwrap())
                .unwrap();
            object.value.as_mut().unwrap()["toolchain_digest"] = digest.into();
        }
        let mut changed = false;
        for i in 0..objects.len() {
            let Some(value) = &objects[i].value else {
                continue;
            };
            let bytes = encoded(value);
            let digest = hash(&bytes);
            if digest == objects[i].digest {
                continue;
            }
            changed = true;
            let previous = std::mem::replace(&mut objects[i].digest, digest.clone());
            objects[i].bytes = bytes;
            replace(&mut header, &previous, &digest);
            for object in &mut objects {
                if let Some(value) = &mut object.value {
                    replace(value, &previous, &digest);
                }
            }
        }
        if !changed {
            settled = true;
            break;
        }
    }
    assert!(settled, "fixture digest graph must converge");
    objects.sort_unstable_by(|a, b| a.digest.cmp(&b.digest));
    header["objects"] = objects
        .iter()
        .map(|o| json!({"digest":o.digest,"kind":o.kind.as_str(),"length":o.bytes.len()}))
        .collect();
    let approved = header["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| ApprovedCatalogRow {
            target: row["target"].as_str().unwrap().into(),
            profile: if row["profile"] == "development" {
                BuildProfile::Development
            } else {
                BuildProfile::Release
            },
            qualification: Digest::parse(row["qualification"].as_str().unwrap()).unwrap(),
        })
        .collect();
    let bytes = encoded(&header);
    let selected = HostCatalogSelection::new(
        Digest::parse(&hash(&bytes)).unwrap(),
        approved,
        MAX_CATALOG_BYTES,
    )
    .unwrap();
    let input = CatalogInput {
        catalog: Arc::from(bytes),
        objects: objects
            .into_iter()
            .map(|o| InventoryInput {
                digest: Digest::parse(&o.digest).unwrap(),
                kind: o.kind,
                bytes: Arc::from(o.bytes),
            })
            .collect(),
    };
    Arc::new(
        CheckedToolchainCatalog::admit(
            input,
            &selected,
            CompilerIdentity {
                release_version: rava_stdlib::TOOLCHAIN_VERSION,
                language_profile: rava_stdlib::LANGUAGE_PROFILE,
                compiler: &hash(compiler_bytes),
                core_catalog: rava_stdlib::CORE_CATALOG_DIGEST,
                private_bridge: rava_stdlib::BRIDGE_DIGEST,
                standard_bundle: rava_stdlib::BUNDLE_DIGEST,
            },
            CatalogAllowance::default(),
        )
        .unwrap(),
    )
}

pub fn configuration(hash: impl Fn(&[u8]) -> String) -> CheckedConfiguration {
    catalog(hash)
        .select(
            ConfigurationSelection {
                root_configuration: None,
                root_features: &[],
                target: rava_stdlib::TARGET,
                profile: BuildProfile::Development,
            },
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap()
}
