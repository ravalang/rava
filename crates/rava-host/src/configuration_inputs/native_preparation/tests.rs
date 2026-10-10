use super::*;
use crate::configuration_inputs::{
    native_files::{ObservedNativeNamespaces, tests::catalog},
    native_host::tests::live,
    native_plan::{NativeLocation, NativeLocations},
    tests::Fixture,
};
use rava_source::configuration::{
    BuildProfile, CatalogAllowance, CheckedToolchainCatalog, ConfigurationSelection, ObjectKind,
    PathSlot,
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
fn trace(plan: &BoundNativePlan<'_>, stage: DriverStage) -> String {
    let mut value = String::new();
    for command in plan
        .expanded()
        .iter()
        .find(|row| row.stage() == stage)
        .unwrap()
        .commands()
    {
        for arg in std::iter::once(command.executable().as_os_str())
            .chain(command.arguments().iter().map(|v| v.as_os_str()))
        {
            value.push_str(" \"");
            value.push_str(
                &arg.to_str()
                    .unwrap()
                    .replace('\\', "\\\\")
                    .replace('"', "\\\""),
            );
            value.push('"');
        }
        value.push('\n');
    }
    value
}
fn locations(catalog: &CheckedToolchainCatalog, root: &Path) -> NativeLocations {
    NativeLocations::from_rows(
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
            .map(|row| NativeLocation {
                inventory: row.digest.clone(),
                root: root.into(),
            })
            .collect(),
    )
}
fn with_native(
    run: impl for<'a> FnOnce(
        &Path,
        &BoundNativePlan<'a>,
        &mut ObservedNativeNamespaces<'a>,
        &BoundNativePlan<'a>,
    ),
) {
    let mut fixture = Fixture::new();
    let host = live();
    let root = fixture.root.join("native café inputs 🌱");
    let stage = fixture.root.join("private stage");
    fs::create_dir(&stage).unwrap();
    fs::write(stage.join("module.ll"), "fixture IR").unwrap();
    fs::write(stage.join("module.o"), "").unwrap();
    let script = {
        let catalog = fixture.load(CatalogAllowance::default()).unwrap();
        let config = catalog
            .select(
                ConfigurationSelection {
                    root_configuration: None,
                    root_features: &[],
                    target: &host.target,
                    profile: BuildProfile::Development,
                },
                MAX_CONFIGURATION_BYTES,
            )
            .unwrap();
        let locations = locations(&catalog, &root);
        let plan =
            BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
        format!(
            "#!/bin/sh\nstage=link\nphase=execute\nfor arg do\n [ \"$arg\" = '-c' ] && stage=compile\n [ \"$arg\" = '-###' ] && phase=probe\ndone\nprintf '%s:%s\\n' \"$stage\" \"$phase\" >> {}\nmode=ok\nif [ -f {} ]; then IFS= read -r mode < {}; fi\ncase \"$mode\" in\n exit) exit 17;;\n signal) kill -TERM $$;;\n stdout) printf unexpected; exit 0;;\n hang) while :; do :; done;;\n mutate) printf changed >> {};;\nesac\nif [ \"$phase\" = probe ]; then\n if [ \"$mode\" = trace ]; then printf ' \"/changed\"\\n' >&2;\n elif [ \"$stage\" = compile ]; then printf '%s' {} >&2;\n else printf '%s' {} >&2; fi\nelse\n if [ \"$stage\" = compile ]; then printf object > {}; else printf executable > {}; fi\nfi\nexit 0\n",
            quote(stage.join("actions").to_str().unwrap()),
            quote(stage.join("mode").to_str().unwrap()),
            quote(stage.join("mode").to_str().unwrap()),
            quote(plan.slot(PathSlot::Runtime).to_str().unwrap()),
            quote(&trace(&plan, DriverStage::Compile)),
            quote(&trace(&plan, DriverStage::Link)),
            quote(plan.slot(PathSlot::Object).to_str().unwrap()),
            quote(plan.slot(PathSlot::Output).to_str().unwrap())
        )
    };
    catalog::rewrite(&mut fixture, |value| {
        if value["schema"] == "rava.target-image" && value["target"] == host.target {
            value["os"] = serde_json::json!({"name":host.os.name,"version":host.os.version,"build":host.os.build});
            value["abi"] = serde_json::json!({"family":host.abi.family,"version":host.abi.version});
        }
        if let Some(files) = value.get_mut("files").and_then(|v| v.as_array_mut()) {
            for file in files {
                if file["path"] == "bin/cc" {
                    file["length"] = (script.len() as u64).into();
                    file["digest"] = crate::hash(script.as_bytes()).into();
                }
            }
        }
    });
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = catalog
        .select(
            ConfigurationSelection {
                root_configuration: None,
                root_features: &[],
                target: &host.target,
                profile: BuildProfile::Development,
            },
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap();
    let locations = locations(&catalog, &root);
    for object in &catalog.record().objects {
        let files = if let Some(value) = catalog.artifact(&object.digest) {
            &value.files
        } else if let Some(value) = catalog.native_tool(&object.digest) {
            &value.files
        } else if let Some(value) = catalog.tool_data(&object.digest) {
            &value.files
        } else {
            continue;
        };
        for file in files {
            let path = root.join(&file.path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let bytes = if file.path == "bin/cc" {
                script.clone()
            } else {
                format!("fixture payload for {}", file.path)
            };
            assert_eq!(bytes.len() as u64, file.length);
            assert_eq!(crate::hash(bytes.as_bytes()), file.digest.as_str());
            fs::write(&path, bytes).unwrap();
            fs::set_permissions(
                &path,
                fs::Permissions::from_mode(if file.executable { 0o750 } else { 0o640 }),
            )
            .unwrap();
        }
    }
    for object in &catalog.record().objects {
        if let Some(data) = catalog.tool_data(&object.digest) {
            for alias in &data.aliases {
                let path = root.join(&alias.path);
                if path.symlink_metadata().is_ok() {
                    continue;
                }
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                symlink(root.join(&alias.target), path).unwrap();
            }
        }
    }
    let original =
        BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
    let mut observed =
        ObservedNativeNamespaces::observe(&original, MAX_CONFIGURATION_BYTES).unwrap();
    let canonical = observed
        .canonical_locations(MAX_CONFIGURATION_BYTES)
        .unwrap();
    let plan =
        BoundNativePlan::bind_canonical(&observed, &canonical, MAX_CONFIGURATION_BYTES).unwrap();
    run(&stage, &original, &mut observed, &plan);
}
fn actions(stage: &Path) -> String {
    fs::read_to_string(stage.join("actions")).unwrap_or_default()
}
fn mode(stage: &Path, value: &str) {
    fs::write(stage.join("mode"), format!("{value}\n")).unwrap();
}

#[test]
fn preparation_matches_both_probes_before_ordered_execution_and_real_object_link_probe() {
    with_native(|stage, _, observed, plan| {
        let cancel = AtomicBool::new(false);
        let mut prepared =
            PreparedNative::prepare(plan, observed, &cancel, MAX_CONFIGURATION_BYTES).unwrap();
        assert_eq!(actions(stage), "compile:probe\nlink:probe\n");
        assert_eq!(
            prepared.metadata_bytes(),
            size_of::<PreparedNative<'_, '_>>()
        );
        fs::remove_file(plan.slot(PathSlot::Object)).unwrap();
        prepared.run_compile().unwrap();
        assert_eq!(fs::read(plan.slot(PathSlot::Object)).unwrap(), b"object");
        prepared.run_link().unwrap();
        prepared.revalidate().unwrap();
        assert_eq!(
            actions(stage),
            "compile:probe\nlink:probe\ncompile:execute\nlink:probe\nlink:execute\n"
        );
        assert!(matches!(
            prepared.run_compile(),
            Err(NativePreparationError::State)
        ));
    });
}
#[test]
fn limits_cancellation_foreign_stage_and_roots_reject_before_launch() {
    with_native(|stage, original, observed, plan| {
        let cancel = AtomicBool::new(false);
        assert!(matches!(
            PreparedNative::prepare(
                plan,
                observed,
                &cancel,
                size_of::<PreparedNative<'_, '_>>() - 1
            ),
            Err(NativePreparationError::Input(_))
        ));
        cancel.store(true, Ordering::Release);
        assert!(matches!(
            PreparedNative::prepare(plan, observed, &cancel, MAX_CONFIGURATION_BYTES),
            Err(NativePreparationError::Cancelled)
        ));
        cancel.store(false, Ordering::Release);
        let other_stage = stage.join("other");
        let other = BoundNativePlan::bind(
            original.configuration(),
            plan.locations(),
            &other_stage,
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap();
        assert!(matches!(
            PreparedNative::prepare(&other, observed, &cancel, MAX_CONFIGURATION_BYTES),
            Err(NativePreparationError::Input(LoadError::Changed))
        ));
        let changed = NativeLocations::from_rows(
            plan.locations()
                .rows()
                .iter()
                .map(|row| NativeLocation {
                    inventory: row.inventory.clone(),
                    root: row.root.join("other"),
                })
                .collect(),
        );
        assert!(matches!(
            BoundNativePlan::bind_canonical(observed, &changed, MAX_CONFIGURATION_BYTES),
            Err(LoadError::Changed)
        ));
        assert_eq!(actions(stage), "");
    });
}
#[test]
fn altered_trace_and_tool_failure_keep_stage_and_settlement_and_stop_preparation() {
    for failure in ["trace", "exit", "signal", "stdout"] {
        with_native(|stage, _, observed, plan| {
            mode(stage, failure);
            let cancel = AtomicBool::new(false);
            let error = PreparedNative::prepare(plan, observed, &cancel, MAX_CONFIGURATION_BYTES)
                .unwrap_err();
            match (failure, error) {
                ("trace", NativePreparationError::Input(LoadError::Changed)) => {}
                (name, NativePreparationError::Process(value)) => {
                    assert_eq!(value.stage, DriverStage::Compile);
                    assert_eq!(value.phase, NativePhase::Probe);
                    assert!(
                        value.spawned
                            && value.settlement.leader_reaped
                            && value.settlement.group_absent
                    );
                    match name {
                        "exit" => assert_eq!(value.exit_code, Some(17)),
                        "signal" => assert_eq!(value.signal, Some(libc::SIGTERM)),
                        "stdout" => assert_eq!(
                            value.fault,
                            Some(Fault::OutputLimit(test_process::Stream::Stdout))
                        ),
                        _ => panic!("unexpected mode"),
                    }
                }
                pair => panic!("unexpected {pair:?}"),
            }
            assert_eq!(actions(stage), "compile:probe\n");
        });
    }
}
#[test]
fn mutations_during_probe_and_between_execution_stages_invalidate_preparation() {
    with_native(|stage, _, observed, plan| {
        mode(stage, "mutate");
        let cancel = AtomicBool::new(false);
        assert!(matches!(
            PreparedNative::prepare(plan, observed, &cancel, MAX_CONFIGURATION_BYTES),
            Err(NativePreparationError::Input(LoadError::Changed))
        ));
        assert_eq!(actions(stage), "compile:probe\n");
    });
    with_native(|stage, _, observed, plan| {
        let cancel = AtomicBool::new(false);
        let mut prepared =
            PreparedNative::prepare(plan, observed, &cancel, MAX_CONFIGURATION_BYTES).unwrap();
        prepared.run_compile().unwrap();
        fs::write(plan.slot(PathSlot::Runtime), "changed").unwrap();
        assert!(matches!(
            prepared.run_link(),
            Err(NativePreparationError::Input(LoadError::Changed))
        ));
        assert!(matches!(
            prepared.run_link(),
            Err(NativePreparationError::State)
        ));
        assert_eq!(
            actions(stage),
            "compile:probe\nlink:probe\ncompile:execute\n"
        );
    });
}
#[test]
fn command_scratch_bound_and_exact_cleared_command_shape_are_checked_before_construction() {
    with_native(|stage, _, _, plan| {
        for which in [DriverStage::Compile, DriverStage::Link] {
            for phase in [NativePhase::Probe, NativePhase::Execution] {
                let bound = command_bytes(plan, which, phase);
                assert!(command(plan, which, phase, bound - 1).is_err());
                let (command, receipt) = command(plan, which, phase, bound).unwrap();
                assert_eq!(receipt, bound);
                assert_eq!(command.get_program(), selected(plan, which).executable());
                let mut expected: Vec<_> = selected(plan, which)
                    .arguments()
                    .iter()
                    .map(|a| a.as_os_str())
                    .collect();
                if phase == NativePhase::Probe {
                    expected.push(std::ffi::OsStr::new("-###"));
                }
                assert_eq!(command.get_args().collect::<Vec<_>>(), expected);
                assert_eq!(command.get_current_dir(), Some(Path::new("/")));
                assert_eq!(
                    command.get_envs().collect::<Vec<_>>(),
                    plan.environment()
                        .iter()
                        .map(|v| (v.name(), Some(v.value())))
                        .collect::<Vec<_>>()
                );
            }
        }
        assert_eq!(actions(stage), "");
    });
}
#[test]
fn canonical_bindings_credit_shared_stage_and_scratch_limit_recovers() {
    with_native(|stage, original, observed, plan| {
        let stage_owner = stage.to_path_buf();
        let ordinary = BoundNativePlan::bind(
            original.configuration(),
            plan.locations(),
            &stage_owner,
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap();
        assert_eq!(
            ordinary.metadata_bytes() - plan.metadata_bytes(),
            size_of::<PathBuf>() + stage_owner.capacity()
        );
        assert!(observed.revalidate_revisions_with_scratch(0).is_err());
        observed
            .revalidate_revisions_with_scratch(MAX_CONFIGURATION_BYTES)
            .unwrap();
        observed
            .revalidate_with_scratch(MAX_CONFIGURATION_BYTES)
            .unwrap();
        assert!(observed.canonical_locations(0).is_err());
        let copy = observed
            .canonical_locations(MAX_CONFIGURATION_BYTES)
            .unwrap();
        assert_eq!(copy.metadata_bytes(), plan.locations().metadata_bytes());
        let bound = copy.metadata_bytes() + super::super::PATH_SCRATCH;
        assert!(observed.canonical_locations(bound - 1).is_err());
        observed.canonical_locations(bound).unwrap();
    });
}

#[test]
fn active_probe_cancellation_settles_the_selected_tool() {
    with_native(|stage, _, observed, plan| {
        mode(stage, "hang");
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                while actions(stage).is_empty() && std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                cancel.store(true, Ordering::Release);
            });
            let error = PreparedNative::prepare(plan, observed, &cancel, MAX_CONFIGURATION_BYTES)
                .unwrap_err();
            let NativePreparationError::Process(value) = error else {
                panic!("{error:?}")
            };
            assert!(value.spawned && value.cancelled);
            assert!(value.settlement.leader_reaped && value.settlement.group_absent);
            assert_eq!(value.stage, DriverStage::Compile);
            assert_eq!(actions(stage), "compile:probe\n");
        });
    });
}
