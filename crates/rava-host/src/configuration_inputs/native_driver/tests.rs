use super::*;
use crate::configuration_inputs::{native_driver::*, native_plan::*};
use rava_source::configuration::{CheckedConfiguration, DriverStage, MAX_CONFIGURATION_BYTES};
use std::mem::size_of;

fn configuration(catalog: &Arc<CheckedToolchainCatalog>, target: &str) -> CheckedConfiguration {
    catalog
        .select(
            ConfigurationSelection {
                root_configuration: None,
                root_features: &[],
                target,
                profile: BuildProfile::Development,
            },
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap()
}
fn locations(catalog: &CheckedToolchainCatalog) -> NativeLocations {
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
            .enumerate()
            .map(|(index, row)| NativeLocation {
                inventory: row.digest.clone(),
                root: PathBuf::from(format!(
                    "/rava-no-inputs/ação \"quote\" slash\\/inventory-{index}"
                )),
            })
            .collect(),
    )
}
fn trace(plan: &BoundNativePlan<'_>, stage: DriverStage) -> String {
    let mut trace = String::from("clang version retained\nTarget: admitted\n(in-process)\n");
    for command in plan
        .expanded()
        .iter()
        .find(|row| row.stage() == stage)
        .unwrap()
        .commands()
    {
        for value in std::iter::once(command.executable().as_os_str())
            .chain(command.arguments().iter().map(|value| value.as_os_str()))
        {
            trace.push_str(" \"");
            for character in value.to_str().unwrap().chars() {
                if matches!(character, '\\' | '"') {
                    trace.push('\\');
                }
                trace.push(character);
            }
            trace.push('"');
        }
        trace.push('\n');
    }
    trace
}

#[test]
fn exact_stage_traces_bind_the_admitted_plan_without_opening_paths() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let roots = locations(&catalog);
    let directory = PathBuf::from("/rava-no-inputs/private space 🦀");
    for target in ["aarch64-apple-darwin", "aarch64-unknown-linux-gnu"] {
        let config = configuration(&catalog, target);
        let plan =
            BoundNativePlan::bind(&config, &roots, &directory, MAX_CONFIGURATION_BYTES).unwrap();
        for stage in [DriverStage::Compile, DriverStage::Link] {
            let trace = trace(&plan, stage);
            let checked =
                check_driver_trace(&plan, stage, &[], trace.as_bytes(), MAX_CONFIGURATION_BYTES)
                    .unwrap();
            assert!(std::ptr::eq(checked.plan(), &plan));
            assert_eq!(checked.stage(), stage);
            assert_eq!(
                checked.metadata_bytes(),
                size_of::<CheckedDriverTrace<'_>>()
            );
        }
    }
    assert!(!directory.exists());
}

#[test]
fn altered_stage_order_arguments_and_extra_commands_reject() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let roots = locations(&catalog);
    let config = configuration(&catalog, "aarch64-apple-darwin");
    let directory = PathBuf::from("/rava-no-inputs/private");
    let plan = BoundNativePlan::bind(&config, &roots, &directory, MAX_CONFIGURATION_BYTES).unwrap();
    let original = trace(&plan, DriverStage::Compile);
    for changed in [
        original.replace("/rava-no-inputs", "/different-inputs"),
        original.replace("module.ll", "substituted.ll"),
        original.replacen(" \"-cc1\"", " \"-cc2\"", 1),
        original.replacen(" \"-cc1\"", "", 1),
        format!("{original} \"/extra/command\"\n"),
        trace(&plan, DriverStage::Link),
    ] {
        assert_ne!(changed, original);
        assert!(matches!(
            check_driver_trace(
                &plan,
                DriverStage::Compile,
                &[],
                changed.as_bytes(),
                MAX_CONFIGURATION_BYTES
            ),
            Err(LoadError::Changed)
        ));
    }
    let command = original
        .lines()
        .find(|line| line.starts_with(" \""))
        .unwrap();
    let mut arguments: Vec<_> = command.split(" \"").collect();
    arguments.swap(2, 3);
    let swapped = arguments.join(" \"");
    assert!(matches!(
        check_driver_trace(
            &plan,
            DriverStage::Compile,
            &[],
            swapped.as_bytes(),
            MAX_CONFIGURATION_BYTES
        ),
        Err(LoadError::Changed)
    ));
}

#[test]
fn invalid_streams_and_late_grammar_errors_keep_their_classification() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let roots = locations(&catalog);
    let config = configuration(&catalog, "aarch64-apple-darwin");
    let directory = PathBuf::from("/rava-no-inputs/private");
    let plan = BoundNativePlan::bind(&config, &roots, &directory, MAX_CONFIGURATION_BYTES).unwrap();
    let original = trace(&plan, DriverStage::Compile);
    for (stdout, stderr) in [
        (&b"unexpected"[..], original.as_bytes()),
        (&b""[..], &b"\xff"[..]),
        (&b""[..], &b" \"/different\"\nwarning: failure\n"[..]),
        (&b""[..], &b"clang version banner only\n"[..]),
    ] {
        assert!(matches!(
            check_driver_trace(
                &plan,
                DriverStage::Compile,
                stdout,
                stderr,
                MAX_CONFIGURATION_BYTES
            ),
            Err(LoadError::Invalid(_))
        ));
    }
    // A content mismatch still consumes the bounded grammar, so a later limit
    // keeps its structured classification rather than becoming Changed.
    let excess = " \"/different\"\n".repeat(17);
    assert!(matches!(
        check_driver_trace(
            &plan,
            DriverStage::Compile,
            &[],
            excess.as_bytes(),
            MAX_CONFIGURATION_BYTES
        ),
        Err(LoadError::Configuration(error)) if error.limit.is_some()
    ));
}

#[test]
fn raw_output_and_shared_metadata_allowances_have_exact_boundaries() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let roots = locations(&catalog);
    let config = configuration(&catalog, "aarch64-unknown-linux-gnu");
    let directory = PathBuf::from("/rava-no-inputs/private");
    let plan = BoundNativePlan::bind(&config, &roots, &directory, MAX_CONFIGURATION_BYTES).unwrap();
    let original = trace(&plan, DriverStage::Compile);
    let mut low = 0;
    let mut high = 1024;
    while low < high {
        let middle = low + (high - low) / 2;
        if check_driver_trace(
            &plan,
            DriverStage::Compile,
            &[],
            original.as_bytes(),
            middle,
        )
        .is_ok()
        {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    let checked =
        check_driver_trace(&plan, DriverStage::Compile, &[], original.as_bytes(), low).unwrap();
    assert!(checked.metadata_bytes() < low);
    assert!(
        matches!(check_driver_trace(&plan, DriverStage::Compile, &[], original.as_bytes(), low - 1), Err(LoadError::Configuration(error)) if error.limit.is_some_and(|limit| limit.observed == low && limit.maximum == low - 1))
    );
    let maximum = 1024 * 1024;
    let mut exact = format!(
        "clang version {}\n{original}",
        "x".repeat(maximum - original.len() - "clang version \n".len())
    );
    assert_eq!(exact.len(), maximum);
    check_driver_trace(&plan, DriverStage::Compile, &[], exact.as_bytes(), low).unwrap();
    assert!(
        matches!(check_driver_trace(&plan, DriverStage::Compile, b"x", exact.as_bytes(), low), Err(LoadError::Configuration(error)) if error.limit.is_some_and(|limit| limit.observed == maximum + 1))
    );
    exact.push('\n');
    assert!(
        matches!(check_driver_trace(&plan, DriverStage::Compile, &[], exact.as_bytes(), low), Err(LoadError::Configuration(error)) if error.limit.is_some_and(|limit| limit.observed == maximum + 1))
    );
}
