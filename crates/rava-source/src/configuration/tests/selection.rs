use super::*;
use std::sync::Arc;

fn hash(bytes: &[u8]) -> Digest {
    Digest::parse(&format!("{:x}", sha2::Sha256::digest(bytes))).unwrap()
}
fn configuration(catalog: &Arc<CheckedToolchainCatalog>) -> CheckedConfiguration {
    catalog
        .select(
            ConfigurationSelection {
                root_configuration: Some("fixture"),
                root_features: &["alpha", "beta"],
                target: "aarch64-apple-darwin",
                profile: BuildProfile::Development,
            },
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap()
}

#[test]
fn restores_every_independent_configuration_through_its_approved_row() {
    let catalog = Arc::new(admitted(CatalogAllowance::default()).unwrap());
    for target in ["aarch64-apple-darwin", "aarch64-unknown-linux-gnu"] {
        for profile in [BuildProfile::Development, BuildProfile::Release] {
            let bytes =
                std::fs::read(fixture_root().join(format!("{target}-{}.json", profile.as_str())))
                    .unwrap();
            let expected = hash(&bytes);
            let restored = catalog
                .select_canonical(&bytes, &expected, MAX_CONFIGURATION_BYTES)
                .unwrap();
            assert_eq!(restored.canonical_bytes(), bytes);
            assert_eq!(restored.digest(), &expected);
            assert!(Arc::ptr_eq(restored.catalog(), &catalog));
        }
    }
    let plain = catalog
        .select(
            ConfigurationSelection {
                root_configuration: None,
                root_features: &[],
                target: "aarch64-apple-darwin",
                profile: BuildProfile::Release,
            },
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap();
    assert!(
        catalog
            .select_canonical(
                plain.canonical_bytes(),
                plain.digest(),
                MAX_CONFIGURATION_BYTES
            )
            .is_ok()
    );
}

#[test]
fn digest_and_entire_catalog_selected_contract_are_required() {
    let catalog = Arc::new(admitted(CatalogAllowance::default()).unwrap());
    let configuration = configuration(&catalog);
    assert_eq!(
        catalog
            .select_canonical(
                configuration.canonical_bytes(),
                &digest('0'),
                MAX_CONFIGURATION_BYTES
            )
            .unwrap_err()
            .kind,
        ConfigurationErrorKind::Identity
    );
    for pointer in [
        "/toolchain/compiler",
        "/toolchain/runtime",
        "/toolchain/profile_settings",
        "/expected_standard_bundle_digest",
        "/language_profile",
        "/host_build_profile",
    ] {
        let mut changed: serde_json::Value =
            serde_json::from_slice(configuration.canonical_bytes()).unwrap();
        *changed.pointer_mut(pointer).unwrap() = "0".repeat(64).into();
        let bytes = crate::canonical::encode(&changed, MAX_CONFIGURATION_BYTES).unwrap();
        assert_eq!(
            catalog
                .select_canonical(&bytes, &hash(&bytes), MAX_CONFIGURATION_BYTES)
                .unwrap_err()
                .kind,
            ConfigurationErrorKind::Identity,
            "{pointer}"
        );
    }
}

#[test]
fn canonical_closed_fields_and_root_feature_rules_are_preserved() {
    let catalog = Arc::new(admitted(CatalogAllowance::default()).unwrap());
    let configuration = configuration(&catalog);
    let original: serde_json::Value =
        serde_json::from_slice(configuration.canonical_bytes()).unwrap();
    let mut variants = Vec::new();
    let mut value = original.clone();
    value["extra"] = true.into();
    variants.push(value);
    let mut value = original.clone();
    value["root_features"] = serde_json::json!(["beta", "alpha"]);
    variants.push(value);
    let mut value = original.clone();
    value["root_features"] = serde_json::json!(["alpha", "alpha"]);
    variants.push(value);
    let mut value = original.clone();
    value["root_configuration"] = serde_json::Value::Null;
    variants.push(value);
    let mut value = original.clone();
    value["root_features"] = serde_json::json!(["a", "b", "c", "d", "e", "f", "g"]);
    variants.push(value);
    let mut value = original.clone();
    value["engines"] = serde_json::json!(["native"]);
    variants.push(value);
    let mut value = original.clone();
    value["version"] = 2.into();
    variants.push(value);
    for value in variants {
        let bytes = crate::canonical::encode(&value, MAX_CONFIGURATION_BYTES).unwrap();
        assert!(
            catalog
                .select_canonical(&bytes, &hash(&bytes), MAX_CONFIGURATION_BYTES)
                .is_err()
        );
    }
    let bytes = serde_json::to_vec_pretty(&original).unwrap();
    assert!(
        catalog
            .select_canonical(&bytes, &hash(&bytes), MAX_CONFIGURATION_BYTES)
            .is_err()
    );
}

#[test]
fn retained_bytes_do_not_grant_catalog_row_approval() {
    let catalog = Arc::new(admitted(CatalogAllowance::default()).unwrap());
    let configuration = configuration(&catalog);
    let (input, mut selection) = fixture();
    selection
        .approved
        .retain(|row| row.target != "aarch64-apple-darwin");
    let restricted = Arc::new(admit_input(input, &selection, CatalogAllowance::default()).unwrap());
    assert_eq!(
        restricted
            .select_canonical(
                configuration.canonical_bytes(),
                configuration.digest(),
                MAX_CONFIGURATION_BYTES
            )
            .unwrap_err()
            .kind,
        ConfigurationErrorKind::Approval
    );
}

#[test]
fn parser_and_selected_configuration_share_the_exact_remaining_allowance() {
    let catalog = Arc::new(admitted(CatalogAllowance::default()).unwrap());
    let configuration = configuration(&catalog);
    let (mut low, mut high) = (0, MAX_CONFIGURATION_BYTES);
    while low < high {
        let middle = low + (high - low) / 2;
        if catalog
            .select_canonical(
                configuration.canonical_bytes(),
                configuration.digest(),
                middle,
            )
            .is_ok()
        {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    let restored = catalog
        .select_canonical(configuration.canonical_bytes(), configuration.digest(), low)
        .unwrap();
    assert_eq!(restored.metadata_bytes(), configuration.metadata_bytes());
    assert!(low > restored.metadata_bytes());
    assert_eq!(
        catalog
            .select_canonical(
                configuration.canonical_bytes(),
                configuration.digest(),
                low - 1
            )
            .unwrap_err()
            .kind,
        ConfigurationErrorKind::Limit
    );
}
