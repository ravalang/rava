use super::*;
use crate::configuration_inputs::native_plan::*;
use rava_source::configuration::{CheckedConfiguration, DriverStage, PathSlot, PrivateDirectory};
use std::ffi::OsStr;

fn configuration(catalog: &Arc<CheckedToolchainCatalog>, target: &str) -> CheckedConfiguration {
    catalog
        .select(
            ConfigurationSelection {
                root_configuration: None,
                root_features: &[],
                target,
                profile: BuildProfile::Development,
            },
            32 * 1024 * 1024,
        )
        .unwrap()
}
fn location_rows(catalog: &CheckedToolchainCatalog, prefix: &Path) -> Vec<NativeLocation> {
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
        .map(|(index, row)| NativeLocation {
            inventory: row.digest.clone(),
            root: prefix.join(format!("inventory-{index}")),
        })
        .collect()
}
fn locations(catalog: &CheckedToolchainCatalog, prefix: &Path) -> NativeLocations {
    NativeLocations::from_rows(location_rows(catalog, prefix))
}
fn bound_root<'a>(locations: &'a NativeLocations, digest: &Digest) -> &'a Path {
    &locations
        .rows()
        .iter()
        .find(|row| row.inventory == *digest)
        .unwrap()
        .root
}
fn arguments(command: &BoundCommand) -> Vec<String> {
    command
        .arguments()
        .iter()
        .map(|value| value.to_str().unwrap().into())
        .collect()
}

#[test]
fn native_plan_uses_selected_profile_paths_and_complete_environment_without_opening_them() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    for target in ["aarch64-apple-darwin", "aarch64-unknown-linux-gnu"] {
        let config = configuration(&catalog, target);
        let roots = locations(&catalog, Path::new("/not-present-rava/inputs"));
        let stage = PathBuf::from("/not-present-rava/stage");
        let plan = BoundNativePlan::bind(&config, &roots, &stage, 32 * 1024 * 1024).unwrap();
        assert!(!stage.exists());
        assert!(std::ptr::eq(plan.configuration(), &config));
        assert!(std::ptr::eq(plan.locations(), &roots));
        assert_eq!(plan.working_directory(), Path::new("/"));
        assert!(plan.clears_environment());
        let chain = &config.record().toolchain;
        let cc = bound_root(&roots, &chain.native_tools[0].digest).join("bin/cc");
        let runtime = bound_root(&roots, &chain.runtime).join("bin/librava_runtime.a");
        assert_eq!(plan.compile().executable(), cc);
        assert_eq!(plan.link().executable(), cc);
        assert_eq!(plan.slot(PathSlot::Runtime), runtime);
        assert_eq!(plan.slot(PathSlot::Source), stage.join("module.ll"));
        assert_eq!(plan.slot(PathSlot::Object), stage.join("module.o"));
        assert_eq!(plan.slot(PathSlot::Output), stage.join("application"));
        assert_eq!(
            arguments(plan.compile()),
            vec![
                "--no-default-config".into(),
                format!("--target={target}"),
                "-Wno-override-module".into(),
                "-O0".into(),
                "-x".into(),
                "ir".into(),
                "-c".into(),
                stage.join("module.ll").display().to_string(),
                "-o".into(),
                stage.join("module.o").display().to_string(),
            ]
        );
        let link = arguments(plan.link());
        assert_eq!(link[3], runtime.to_str().unwrap());
        assert_eq!(plan.expanded()[0].stage(), DriverStage::Compile);
        assert_eq!(plan.expanded()[1].stage(), DriverStage::Link);
        assert_eq!(
            plan.expanded()[1].commands()[0].executable(),
            cc.parent().unwrap().join("ld")
        );
        let expanded = arguments(&plan.expanded()[0].commands()[0]);
        assert!(expanded.iter().any(|arg| {
            arg.starts_with("--fixture=/not-present-rava/inputs/inventory-")
                && arg.ends_with("/lib/sysroot")
        }));
        assert!(
            expanded
                .iter()
                .any(|arg| arg.starts_with("-resource-dir=/not-present-rava/inputs/inventory-"))
        );
        let values: Vec<_> = plan
            .environment()
            .iter()
            .map(|entry| {
                (
                    entry.name().to_str().unwrap(),
                    entry.value().to_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            values.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            if target == "aarch64-apple-darwin" {
                vec!["HOME", "LANG", "LC_ALL", "PATH", "SDKROOT", "TMPDIR", "TZ"]
            } else {
                vec!["HOME", "LANG", "LC_ALL", "PATH", "TMPDIR", "TZ"]
            }
        );
        assert!(values.contains(&("HOME", "/not-present-rava/stage/home")));
        assert!(values.contains(&("TMPDIR", "/not-present-rava/stage/temporary")));
        assert!(values.contains(&("PATH", "/not-present-rava/stage/tools")));
        assert!(values.contains(&("LANG", "C")));
        assert!(values.contains(&("LC_ALL", "C")));
        assert!(values.contains(&("TZ", "UTC")));
        if target == "aarch64-unknown-linux-gnu" {
            assert!(link.contains(&format!(
                "--ld-path={}",
                cc.parent().unwrap().join("ld").display()
            )));
        } else {
            let sdk = values
                .iter()
                .find(|(name, _)| *name == "SDKROOT")
                .unwrap()
                .1;
            assert!(link.contains(&format!("-L{sdk}/usr/lib")));
            assert!(link.contains(&format!("-L{sdk}/usr/local/lib")));
            assert!(expanded.contains(&sdk.to_owned()));
        }
    }
}

#[test]
fn native_plan_relocation_preserves_operand_boundaries_and_alias_spelling() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = configuration(&catalog, "aarch64-unknown-linux-gnu");
    let roots = locations(
        &catalog,
        Path::new("/relocated/ação with spaces/selected-alias"),
    );
    let stage = PathBuf::from("/relocated/ação with spaces/private");
    let plan = BoundNativePlan::bind(&config, &roots, &stage, 32 * 1024 * 1024).unwrap();
    assert_eq!(
        plan.compile().arguments()[7],
        OsStr::new("/relocated/ação with spaces/private/module.ll")
    );
    let linker = plan.compile().executable().parent().unwrap().join("ld");
    assert!(arguments(plan.link()).contains(&format!("--ld-path={}", linker.display())));
    assert!(linker.to_str().unwrap().contains("selected-alias"));
    assert_eq!(
        plan.private_directory(PrivateDirectory::Home),
        stage.join("home")
    );
    assert_eq!(
        plan.private_directory(PrivateDirectory::Temporary),
        stage.join("temporary")
    );
    assert_eq!(
        plan.private_directory(PrivateDirectory::Tools),
        stage.join("tools")
    );
    assert_eq!(plan.stage_directory(), stage);
}

#[test]
fn native_plan_requires_complete_distinct_physical_inventory_bindings() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = configuration(&catalog, "aarch64-apple-darwin");
    let stage = PathBuf::from("/rava-plan");
    let bind = |roots: &NativeLocations| {
        BoundNativePlan::bind(&config, roots, &stage, 32 * 1024 * 1024).map(|_| ())
    };
    assert!(matches!(
        bind(&NativeLocations::from_rows(vec![])),
        Err(LoadError::InputsMissing)
    ));
    let mut rows = location_rows(&catalog, Path::new("/inputs"));
    rows.retain(|row| row.inventory != config.record().toolchain.runtime);
    assert!(matches!(
        bind(&NativeLocations::from_rows(rows)),
        Err(LoadError::InputsMissing)
    ));
    let mut rows = location_rows(&catalog, Path::new("/inputs"));
    rows.insert(
        0,
        NativeLocation {
            inventory: rows[0].inventory.clone(),
            root: PathBuf::from("/other"),
        },
    );
    assert!(matches!(
        bind(&NativeLocations::from_rows(rows)),
        Err(LoadError::Invalid(_))
    ));
    let mut rows = location_rows(&catalog, Path::new("/inputs"));
    rows.reverse();
    assert!(matches!(
        bind(&NativeLocations::from_rows(rows)),
        Err(LoadError::Invalid(_))
    ));
    for digest in [
        &config.record().toolchain.profile_settings,
        &Digest::parse(&"0".repeat(64)).unwrap(),
    ] {
        assert!(matches!(
            bind(&NativeLocations::from_rows(vec![NativeLocation {
                inventory: digest.clone(),
                root: PathBuf::from("/inputs")
            }])),
            Err(LoadError::Invalid(_))
        ));
    }
}

#[test]
fn native_plan_checks_absolute_expanded_paths_and_root_binding() {
    use std::os::unix::ffi::OsStringExt;
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = configuration(&catalog, "aarch64-apple-darwin");
    let roots = locations(&catalog, Path::new("/inputs"));
    for stage in ["", "/", "relative", "/a/../b", "/a/./b", "/a//b", "/a/"] {
        assert!(
            BoundNativePlan::bind(&config, &roots, &PathBuf::from(stage), 32 * 1024 * 1024)
                .is_err(),
            "{stage}"
        );
    }
    let invalid = PathBuf::from(std::ffi::OsString::from_vec(b"/a\0b".to_vec()));
    assert!(BoundNativePlan::bind(&config, &roots, &invalid, 32 * 1024 * 1024).is_err());
    for stage in [
        format!("/{}", "x".repeat(4092)),
        format!("/{}", vec!["x"; 128].join("/")),
    ] {
        assert!(matches!(
            BoundNativePlan::bind(&config, &roots, &PathBuf::from(stage), 32 * 1024 * 1024),
            Err(LoadError::Configuration(_))
        ));
    }
    let mut rows = location_rows(&catalog, Path::new("/inputs"));
    for row in &mut rows {
        row.root = PathBuf::from("/");
    }
    let rooted = NativeLocations::from_rows(rows);
    let stage = PathBuf::from("/stage");
    let plan = BoundNativePlan::bind(&config, &rooted, &stage, 32 * 1024 * 1024).unwrap();
    assert_eq!(plan.compile().executable(), Path::new("/bin/cc"));
    assert_eq!(
        plan.slot(PathSlot::Runtime),
        Path::new("/bin/librava_runtime.a")
    );
    let mut rows = location_rows(&catalog, Path::new("/inputs"));
    rows[0].root = PathBuf::from("/alias/../escape");
    assert!(
        BoundNativePlan::bind(
            &config,
            &NativeLocations::from_rows(rows),
            &stage,
            32 * 1024 * 1024
        )
        .is_err()
    );
}

#[test]
fn native_plan_accounts_exact_live_capacity_and_one_byte_short() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = configuration(&catalog, "aarch64-unknown-linux-gnu");
    let mut rows = location_rows(&catalog, Path::new("/inputs"));
    rows.reserve_exact(40);
    rows[0].root.reserve_exact(100);
    let roots = NativeLocations::from_rows(rows);
    let mut stage = PathBuf::from("/stage");
    stage.reserve_exact(80);
    let exact = BoundNativePlan::bind(&config, &roots, &stage, 32 * 1024 * 1024)
        .unwrap()
        .metadata_bytes();
    assert_eq!(
        BoundNativePlan::bind(&config, &roots, &stage, exact)
            .unwrap()
            .metadata_bytes(),
        exact
    );
    match BoundNativePlan::bind(&config, &roots, &stage, exact - 1).unwrap_err() {
        LoadError::Configuration(error) => {
            assert_eq!(error.kind, ConfigurationErrorKind::Limit);
            assert_eq!(error.limit.unwrap().maximum, exact - 1);
        }
        error => panic!("{error:?}"),
    }
}
