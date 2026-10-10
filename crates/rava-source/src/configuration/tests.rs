use super::*;
use crate::package_identity::Digest;
use sha2::Digest as _;

mod mutations;
mod namespace;
mod selection;

#[test]
fn catalog_object_index_requires_expected_canonical_header_and_bounded_storage() {
    let (input, selected) = fixture();
    let index = CatalogObjectIndex::read(
        &input.catalog,
        selected.catalog_digest(),
        MAX_INVENTORY_BYTES,
    )
    .unwrap();
    assert_eq!(index.objects().len(), input.objects.len());
    for (indexed, object) in index.objects().iter().zip(&input.objects) {
        assert_eq!(indexed.digest, object.digest);
        assert_eq!(indexed.kind, object.kind);
        assert_eq!(indexed.length, object.bytes.len() as u64);
    }
    assert!(CatalogObjectIndex::read(&input.catalog, &digest('0'), MAX_INVENTORY_BYTES).is_err());
    assert!(CatalogObjectIndex::read(&input.catalog, selected.catalog_digest(), 0).is_err());
    // Parser scratch coexists with the retained header. Find the exact admitted
    // peak, then exercise its one-byte-short boundary independently of its size.
    let (mut low, mut high) = (index.metadata_bytes(), MAX_INVENTORY_BYTES);
    while low < high {
        let middle = low + (high - low) / 2;
        if CatalogObjectIndex::read(&input.catalog, selected.catalog_digest(), middle).is_ok() {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    assert!(CatalogObjectIndex::read(&input.catalog, selected.catalog_digest(), low).is_ok());
    assert!(CatalogObjectIndex::read(&input.catalog, selected.catalog_digest(), low - 1).is_err());
    let mut value: serde_json::Value = serde_json::from_slice(&input.catalog).unwrap();
    let first = value["objects"][0].clone();
    value["objects"].as_array_mut().unwrap().insert(0, first);
    let bytes = crate::canonical::encode(&value, MAX_CATALOG_BYTES).unwrap();
    let hash = Digest::parse(&format!("{:x}", sha2::Sha256::digest(&bytes))).unwrap();
    assert!(CatalogObjectIndex::read(&bytes, &hash, MAX_INVENTORY_BYTES).is_err());
}

fn digest(c: char) -> Digest {
    Digest::parse(&c.to_string().repeat(64)).unwrap()
}
fn toolchain() -> Toolchain {
    Toolchain {
        release_version: "0.1.0-rc.1".into(),
        compiler: digest('1'),
        core_catalog: digest('2'),
        runtime: digest('3'),
        reference_runner: digest('4'),
        private_bridge: digest('5'),
        native_sdk: None,
        rust_toolchain: None,
        native_tools: vec![NativeToolIdentity {
            key: "cc".into(),
            digest: digest('6'),
        }],
        target_image: digest('7'),
        profile_settings: digest('8'),
    }
}
#[test]
fn configuration_preserves_exact_design65_fields_and_encoding_bound() {
    let configuration = Configuration {
        root_configuration: Some("mac-standard".into()),
        root_features: vec![],
        target: "aarch64-apple-darwin".into(),
        profile: BuildProfile::Development,
        language_profile: "test-profile".into(),
        toolchain: toolchain(),
        expected_standard_bundle_digest: digest('9'),
    };
    let bytes = configuration
        .canonical_bytes(MAX_CONFIGURATION_BYTES)
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["schema"], "rava.build-configuration");
    assert_eq!(value["version"], 1);
    assert_eq!(value["engines"], serde_json::json!(["native", "reference"]));
    assert_eq!(value["host_build_profile"], "native-host-v1");
    assert!(value["toolchain"]["native_sdk"].is_null());
    assert!(value["toolchain"]["rust_toolchain"].is_null());
    assert_eq!(value.as_object().unwrap().len(), 11);
    assert_eq!(value["toolchain"].as_object().unwrap().len(), 11);
    assert_eq!(
        bytes,
        crate::canonical::encode(&value, MAX_CONFIGURATION_BYTES).unwrap()
    );
    assert_eq!(configuration.canonical_bytes(bytes.len()).unwrap(), bytes);
    assert!(configuration.canonical_bytes(bytes.len() - 1).is_err());
}

fn fixture_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/configuration")
}
fn fixture() -> (CatalogInput, HostCatalogSelection) {
    use std::sync::Arc;
    let root = fixture_root();
    let catalog = std::fs::read(root.join("catalog.json")).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&catalog).unwrap();
    let index: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("index.json")).unwrap()).unwrap();
    let objects = value["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let id = Digest::parse(row["digest"].as_str().unwrap()).unwrap();
            let kind = match row["kind"].as_str().unwrap() {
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
                _ => panic!("fixture kind"),
            };
            InventoryInput {
                bytes: Arc::from(std::fs::read(root.join("objects").join(id.as_str())).unwrap()),
                digest: id,
                kind,
            }
        })
        .collect();
    let approved = value["rows"]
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
    let selected = HostCatalogSelection::new(
        Digest::parse(index["catalog_digest"].as_str().unwrap()).unwrap(),
        approved,
        MAX_CATALOG_BYTES,
    )
    .unwrap();
    (
        CatalogInput {
            catalog: Arc::from(catalog),
            objects,
        },
        selected,
    )
}
fn admitted(allowance: CatalogAllowance) -> Result<CheckedToolchainCatalog, ConfigurationError> {
    let (input, selected) = fixture();
    admit_input(input, &selected, allowance)
}
fn admit_input(
    input: CatalogInput,
    selected: &HostCatalogSelection,
    allowance: CatalogAllowance,
) -> Result<CheckedToolchainCatalog, ConfigurationError> {
    let header: serde_json::Value = serde_json::from_slice(&input.catalog).unwrap();
    let identity = CompilerIdentity {
        release_version: header["release_version"].as_str().unwrap(),
        language_profile: header["language_profile"].as_str().unwrap(),
        compiler: header["compiler"].as_str().unwrap(),
        core_catalog: header["core_catalog"].as_str().unwrap(),
        private_bridge: header["private_bridge"].as_str().unwrap(),
        standard_bundle: header["expected_standard_bundle_digest"].as_str().unwrap(),
    };
    CheckedToolchainCatalog::admit(input, selected, identity, allowance)
}
#[test]
fn independent_catalog_closure_selects_all_four_exact_configurations() {
    use std::sync::Arc;
    let catalog = Arc::new(admitted(CatalogAllowance::default()).unwrap());
    assert_eq!(catalog.record().objects.len(), 41);
    for target in ["aarch64-apple-darwin", "aarch64-unknown-linux-gnu"] {
        for profile in [BuildProfile::Development, BuildProfile::Release] {
            let input = ConfigurationSelection {
                root_configuration: Some("fixture"),
                root_features: &["alpha", "beta"],
                target,
                profile,
            };
            let selected = catalog.select(input, MAX_CONFIGURATION_BYTES).unwrap();
            let expected =
                std::fs::read(fixture_root().join(format!("{target}-{}.json", profile.as_str())))
                    .unwrap();
            assert_eq!(selected.canonical_bytes(), expected);
            assert!(Arc::ptr_eq(selected.catalog(), &catalog));
            assert_eq!(selected.record().target, target);
            assert_eq!(selected.record().profile, profile);
            assert!(selected.metadata_bytes() < MAX_CONFIGURATION_BYTES);
        }
    }
}
#[test]
fn record_writers_retain_all_independent_inventory_bytes() {
    use catalog::ObjectRecord;
    let catalog = admitted(CatalogAllowance::default()).unwrap();
    assert_eq!(
        catalog.record().canonical_bytes(MAX_CATALOG_BYTES).unwrap(),
        catalog.canonical_bytes()
    );
    for (input, record) in catalog.input.objects.iter().zip(&catalog.records) {
        let encoded = match record {
            ObjectRecord::Artifact(v) => v.canonical_bytes(MAX_INVENTORY_BYTES),
            ObjectRecord::NativeTool(v) => v.canonical_bytes(MAX_INVENTORY_BYTES),
            ObjectRecord::ToolData(v) => v.canonical_bytes(MAX_INVENTORY_BYTES),
            ObjectRecord::TargetImage(v) => v.canonical_bytes(MAX_INVENTORY_BYTES),
            ObjectRecord::ProfileSettings(v) => v.canonical_bytes(MAX_INVENTORY_BYTES),
            ObjectRecord::Qualification(v) => v.canonical_bytes(MAX_INVENTORY_BYTES),
            _ => continue,
        }
        .unwrap();
        assert_eq!(encoded, input.bytes.as_ref(), "{}", input.digest.as_str());
    }
}
#[test]
fn catalog_requires_expected_host_selection_and_unique_framing() {
    let (mut input, selected) = fixture();
    let first = &input.objects[0];
    input.objects.push(InventoryInput {
        digest: Digest::parse(first.digest.as_str()).unwrap(),
        kind: first.kind,
        bytes: first.bytes.clone(),
    });
    assert_eq!(
        admit_input(input, &selected, CatalogAllowance::default())
            .unwrap_err()
            .kind,
        ConfigurationErrorKind::Shape
    );
    let (mut input, selected) = fixture();
    input.objects[0].kind = ObjectKind::Evidence;
    assert_eq!(
        admit_input(input, &selected, CatalogAllowance::default())
            .unwrap_err()
            .kind,
        ConfigurationErrorKind::Shape
    );
    let (mut input, selected) = fixture();
    input.objects.pop();
    assert_eq!(
        admit_input(input, &selected, CatalogAllowance::default())
            .unwrap_err()
            .kind,
        ConfigurationErrorKind::Shape
    );
    let (input, mut selected) = fixture();
    selected.catalog = digest('f');
    assert!(admit_input(input, &selected, CatalogAllowance::default()).is_err());
}
#[test]
fn catalog_admission_and_selection_hold_exact_peak_bounds() {
    let initial = admitted(CatalogAllowance::default()).unwrap();
    let mut low = initial.inventory_bytes();
    let mut high = MAX_INVENTORY_BYTES;
    while low < high {
        let mid = low + (high - low) / 2;
        if admitted(CatalogAllowance {
            inventory: mid,
            evidence: MAX_EVIDENCE_BYTES,
        })
        .is_ok()
        {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    assert!(
        admitted(CatalogAllowance {
            inventory: low,
            evidence: MAX_EVIDENCE_BYTES
        })
        .is_ok()
    );
    let error = admitted(CatalogAllowance {
        inventory: low - 1,
        evidence: MAX_EVIDENCE_BYTES,
    })
    .unwrap_err();
    assert_eq!(error.kind, ConfigurationErrorKind::Limit);
    assert_eq!(error.limit.unwrap().maximum, low - 1);
    assert!(
        admitted(CatalogAllowance {
            inventory: MAX_INVENTORY_BYTES,
            evidence: initial.evidence_bytes()
        })
        .is_ok()
    );
    assert!(
        admitted(CatalogAllowance {
            inventory: MAX_INVENTORY_BYTES,
            evidence: initial.evidence_bytes() - 1
        })
        .is_err()
    );
    let catalog = std::sync::Arc::new(initial);
    let selection = ConfigurationSelection {
        root_configuration: Some("fixture"),
        root_features: &["alpha", "beta"],
        target: "aarch64-apple-darwin",
        profile: BuildProfile::Development,
    };
    let mut low = 0;
    let mut high = MAX_CONFIGURATION_BYTES;
    while low < high {
        let mid = low + (high - low) / 2;
        if catalog.select(selection, mid).is_ok() {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    assert!(catalog.select(selection, low).is_ok());
    assert!(catalog.select(selection, low - 1).is_err());
}
#[test]
fn root_features_and_host_row_authority_remain_explicit() {
    let (input, mut selected) = fixture();
    selected.approved.truncate(1);
    let catalog =
        std::sync::Arc::new(admit_input(input, &selected, CatalogAllowance::default()).unwrap());
    let good = ConfigurationSelection {
        root_configuration: Some("fixture"),
        root_features: &["alpha", "beta"],
        target: "aarch64-apple-darwin",
        profile: BuildProfile::Development,
    };
    assert!(catalog.select(good, MAX_CONFIGURATION_BYTES).is_ok());
    for features in [
        &["beta", "alpha"][..],
        &["alpha", "alpha"][..],
        &["Bad"][..],
    ] {
        assert!(
            catalog
                .select(
                    ConfigurationSelection {
                        root_features: features,
                        ..good
                    },
                    MAX_CONFIGURATION_BYTES
                )
                .is_err()
        );
    }
    assert!(
        catalog
            .select(
                ConfigurationSelection {
                    root_configuration: None,
                    ..good
                },
                MAX_CONFIGURATION_BYTES
            )
            .is_err()
    );
    assert!(
        catalog
            .select(
                ConfigurationSelection {
                    root_configuration: None,
                    root_features: &[],
                    ..good
                },
                MAX_CONFIGURATION_BYTES
            )
            .is_ok()
    );
    assert_eq!(
        catalog
            .select(
                ConfigurationSelection {
                    profile: BuildProfile::Release,
                    ..good
                },
                MAX_CONFIGURATION_BYTES
            )
            .unwrap_err()
            .kind,
        ConfigurationErrorKind::Approval
    );
}
