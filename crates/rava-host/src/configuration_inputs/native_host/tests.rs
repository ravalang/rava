use super::*;
use crate::configuration_inputs::{
    native_files::tests::catalog,
    native_plan::{NativeLocation, NativeLocations},
    tests::Fixture,
};
use rava_source::configuration::{
    Abi, BuildProfile, CatalogAllowance, ConfigurationSelection, ObjectKind, OperatingSystem,
};
use rava_source::package_identity::Digest;
use std::path::PathBuf;

const FIELDS: [Field; 7] = [
    Field::Target,
    Field::Architecture,
    Field::OsName,
    Field::OsVersion,
    Field::OsBuild,
    Field::AbiFamily,
    Field::AbiVersion,
];
fn image(target: &str) -> TargetImage {
    let mac = target.ends_with("darwin");
    TargetImage {
        target: target.into(),
        architecture: "aarch64".into(),
        os: OperatingSystem {
            name: if mac { "macos" } else { "linux" }.into(),
            version: "27.0".into(),
            build: "A1".into(),
        },
        abi: Abi {
            family: if mac { "darwin" } else { "gnu" }.into(),
            version: "1.0".into(),
        },
        sysroot: Digest::parse(&"a".repeat(64)).unwrap(),
        prerequisites: vec![],
        image: None,
    }
}
fn set(image: &mut TargetImage, field: Field, value: &str) {
    *match field {
        Field::Target => &mut image.target,
        Field::Architecture => &mut image.architecture,
        Field::OsName => &mut image.os.name,
        Field::OsVersion => &mut image.os.version,
        Field::OsBuild => &mut image.os.build,
        Field::AbiFamily => &mut image.abi.family,
        Field::AbiVersion => &mut image.abi.version,
    } = value.into();
}
pub(in crate::configuration_inputs) fn live() -> TargetImage {
    let mut value = image("aarch64-apple-darwin");
    os::visit(|field, text| {
        set(&mut value, field, text);
        Ok(())
    })
    .unwrap();
    value
}

#[test]
fn each_platform_field_matches_exactly_for_both_targets() {
    for target in ["aarch64-apple-darwin", "aarch64-unknown-linux-gnu"] {
        let mut value = image(target);
        for field in FIELDS {
            compare(&value, field, field.expected(&value)).unwrap();
            assert!(
                matches!(compare(&value, field, "different"), Err(LoadError::Configuration(error))
                if error.kind == ConfigurationErrorKind::Identity && error.field == field.key())
            );
        }
        // OCI provenance remains recorded in the selected image. It does not
        // replace any running OS/ABI comparison or physical input verification.
        value.image = Some(Digest::parse(&"b".repeat(64)).unwrap());
        for field in FIELDS {
            compare(&value, field, field.expected(&value)).unwrap();
        }
    }
    assert_eq!(architecture("arm64").unwrap(), "aarch64");
    assert_eq!(architecture("aarch64").unwrap(), "aarch64");
    for other in ["", "ARM64", "x86_64", "arm64e"] {
        assert!(
            matches!(architecture(other), Err(LoadError::Configuration(error))
            if error.kind == ConfigurationErrorKind::Unsupported)
        );
    }
}

#[test]
fn bounded_fields_require_complete_valid_text() {
    assert_eq!(text(b"27.0\0").unwrap(), "27.0");
    assert_eq!(text("café\0".as_bytes()).unwrap(), "café");
    for value in [&b""[..], b"\0", b"abc", b"a\0b\0", b"\xff\0"] {
        assert!(text(value).is_err());
    }
    let mut exact = vec![b'x'; MAX_FACT_BYTES];
    exact.push(0);
    assert_eq!(text(&exact).unwrap().len(), MAX_FACT_BYTES);
    exact.insert(0, b'x');
    assert!(matches!(text(&exact), Err(LoadError::Configuration(error))
        if error.limit.is_some_and(|l| l.observed == MAX_FACT_BYTES + 1)));
    assert_eq!(
        os::uname_text(&[b'a' as libc::c_char, 0, b'z' as libc::c_char]).unwrap(),
        "a"
    );
    assert!(os::uname_text(&[b'a' as libc::c_char]).is_err());
}

#[test]
fn live_platform_facts_match_fresh_reads() {
    let value = live();
    os::visit(|field, text| compare(&value, field, text)).unwrap();
    let mut changed = value;
    changed.os.version.push_str("-changed");
    assert!(os::visit(|field, text| compare(&changed, field, text)).is_err());
}

#[test]
fn observed_host_borrows_selected_plan_and_admits_exact_scratch() {
    let current = live();
    let mut fixture = Fixture::new();
    catalog::rewrite(&mut fixture, |value| {
        if value["schema"] == "rava.target-image" && value["target"] == current.target {
            value["os"] = serde_json::json!({"name": current.os.name, "version": current.os.version, "build": current.os.build});
            value["abi"] =
                serde_json::json!({"family": current.abi.family, "version": current.abi.version});
        }
    });
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = catalog
        .select(
            ConfigurationSelection {
                root_configuration: None,
                root_features: &[],
                target: &current.target,
                profile: BuildProfile::Development,
            },
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap();
    let locations = NativeLocations::from_rows(
        catalog
            .record()
            .objects
            .iter()
            .filter(|row| {
                matches!(
                    row.kind,
                    ObjectKind::Artifact | ObjectKind::NativeTool | ObjectKind::ToolData
                )
            })
            .enumerate()
            .map(|(i, row)| NativeLocation {
                inventory: row.digest.clone(),
                root: PathBuf::from(format!("/rava-unavailable-inputs/{i}")),
            })
            .collect(),
    );
    let stage = PathBuf::from("/rava-unavailable-stage");
    let plan = BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
    let exact = size_of::<ObservedNativeHost<'_>>() + os::SCRATCH_BYTES;
    assert!(
        matches!(ObservedNativeHost::observe(&plan, exact - 1), Err(LoadError::Configuration(error))
        if error.limit.is_some_and(|l| l.observed == exact))
    );
    let host = ObservedNativeHost::observe(&plan, exact).unwrap();
    assert!(std::ptr::eq(host.plan(), &plan));
    assert_eq!(host.metadata_bytes(), size_of::<ObservedNativeHost<'_>>());
    host.revalidate(os::SCRATCH_BYTES).unwrap();
    assert!(
        matches!(host.revalidate(os::SCRATCH_BYTES - 1), Err(LoadError::Configuration(error))
        if error.limit.is_some())
    );
    assert!(!stage.exists());
}
