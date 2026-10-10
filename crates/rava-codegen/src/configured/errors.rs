use super::metadata;
use crate::BuildError;
use rava_host::{
    configuration_inputs::{
        LoadError,
        native_preparation::{NativePhase, NativePreparationError},
    },
    source_files::{build_paths, build_publication},
};
use rava_source::{
    Diagnostic,
    configuration::{CheckedConfiguration, DriverStage},
    diagnostic::{Explanation, FactValue, Reason},
};

fn toolchain(message: impl Into<String>, name: &str, requirement: &str, help: &str) -> BuildError {
    let mut explanation = Explanation::new(Reason::BackendToolchain);
    explanation.fact(
        FactValue::Name {
            spelling: name.into(),
            namespace: "native build input".into(),
        },
        None,
    );
    explanation.fact(
        FactValue::Requirement {
            rule: "R065".into(),
            detail: requirement.into(),
        },
        None,
    );
    let mut diagnostic = Diagnostic::error("E_TOOLCHAIN", message).explained(explanation);
    diagnostic.rule = Some("R065");
    diagnostic.notes.push(help.into());
    BuildError::from_diagnostic(diagnostic)
}
fn selected(error: BuildError, configuration: &CheckedConfiguration) -> BuildError {
    let mut diagnostic = error.diagnostic();
    if let Some(explanation) = &mut diagnostic.explanation {
        explanation.fact(
            FactValue::Name {
                spelling: configuration.catalog().digest().as_str().into(),
                namespace: "selected native catalog".into(),
            },
            None,
        );
        explanation.fact(
            FactValue::Name {
                spelling: configuration.record().target.clone(),
                namespace: "native target".into(),
            },
            None,
        );
    }
    BuildError::from_diagnostic(diagnostic)
}
pub(super) fn input(configuration: &CheckedConfiguration, error: LoadError) -> BuildError {
    let error = match error {
        LoadError::Configuration(error) if error.limit.is_some() => {
            let limit = error.limit.expect("checked limit");
            metadata::limit(limit.resource, limit.maximum, limit.observed)
        }
        LoadError::InputsMissing => toolchain(
            "A selected native build input is unavailable.",
            "selected native inputs",
            "Every tool, runtime and target input in the selected catalog must be available.",
            "Restore the selected catalog's inputs, then retry the build.",
        ),
        LoadError::Changed => toolchain(
            "A selected native build input changed during preparation.",
            "selected native inputs",
            "Native execution uses the same physical inputs and namespace recorded during preparation.",
            "Restore those inputs or capture and select the updated native catalog.",
        ),
        LoadError::Invalid(detail) => toolchain(
            "The selected native inputs do not match their build plan.",
            "selected native plan",
            detail,
            "Check the selected catalog and its physical input bindings.",
        ),
        LoadError::Io(error) => toolchain(
            format!(
                "Rava could not read a selected native input ({}).",
                error.kind()
            ),
            "selected native inputs",
            "Selected native files and directories must remain readable.",
            "Check access to the selected catalog's tool, runtime and target inputs.",
        ),
        LoadError::Configuration(error) => toolchain(
            "The selected native Configuration could not be admitted.",
            error.field,
            error.detail,
            "Check the target and profile against the selected native catalog.",
        ),
    };
    selected(error, configuration)
}
pub(super) fn cancelled(configuration: &CheckedConfiguration) -> BuildError {
    selected(
        toolchain(
            "The native build was cancelled.",
            "native build request",
            "Native actions run while the caller keeps this build request active.",
            "Run the build again when ready.",
        ),
        configuration,
    )
}
fn stage(stage: DriverStage, phase: NativePhase) -> &'static str {
    match (stage, phase) {
        (DriverStage::Compile, NativePhase::Probe) => "inspect the native compile plan",
        (DriverStage::Link, NativePhase::Probe) => "inspect the native link plan",
        (DriverStage::Compile, NativePhase::Execution) => "compile native code",
        (DriverStage::Link, NativePhase::Execution) => "link the native executable",
    }
}
pub(super) fn preparation(
    configuration: &CheckedConfiguration,
    error: NativePreparationError,
) -> BuildError {
    match error {
        NativePreparationError::Input(error) => input(configuration, error),
        NativePreparationError::Cancelled => cancelled(configuration),
        NativePreparationError::State => selected(
            toolchain(
                "Native compilation and linking reached an invalid stage order.",
                "native build stages",
                "A matched preparation precedes compilation; successful compilation precedes linking and publication.",
                "Keep this program and report the native build failure to the Rava project.",
            ),
            configuration,
        ),
        NativePreparationError::Io {
            stage: current,
            phase,
            error,
        } => selected(
            toolchain(
                format!(
                    "Rava could not {} ({}).",
                    stage(current, phase),
                    error.kind()
                ),
                "native process supervision",
                "Native process setup and owned cleanup must complete successfully.",
                "Check host process and file-descriptor availability, then retry the build.",
            ),
            configuration,
        ),
        NativePreparationError::Process(process) => {
            let action = stage(process.stage, process.phase);
            let headline = if process.cancelled {
                format!("The native build was cancelled while trying to {action}.")
            } else if let Some(signal) = process.signal {
                format!(
                    "The selected native tool was stopped by signal {signal} while trying to {action}."
                )
            } else if let Some(code) = process.exit_code.filter(|code| *code != 0) {
                format!("The selected native tool could not {action} (exit status {code}).")
            } else {
                format!("Rava could not complete the selected tool action to {action}.")
            };
            let mut explanation = Explanation::new(Reason::BackendTool);
            explanation.fact(
                FactValue::Process {
                    stage: action.into(),
                    failure: if process.cancelled {
                        "cancelled"
                    } else if process.fault.is_some() {
                        "supervision"
                    } else {
                        "exit"
                    }
                    .into(),
                    executable: "selected native tool".into(),
                    launched: process.spawned,
                    exit_code: process.exit_code,
                    signal: process.signal,
                    detail_truncated: false,
                },
                None,
            );
            let detail = format!(
                "fault: {:?}; leader reaped: {}; process group absent: {}; TERM requested: {}; KILL requested: {}",
                process.fault,
                process.settlement.leader_reaped,
                process.settlement.group_absent,
                process.settlement.term_requested,
                process.settlement.kill_requested
            );
            explanation.fact(
                FactValue::External {
                    operation: action.into(),
                    detail,
                },
                None,
            );
            let mut diagnostic = Diagnostic::error("E_TOOLCHAIN", headline).explained(explanation);
            diagnostic.rule = Some("R065");
            diagnostic.notes.push(
                if process.cancelled {
                    "Run the build again when ready."
                } else {
                    "Check the selected native catalog and its host qualification for this target."
                }
                .into(),
            );
            selected(BuildError::from_diagnostic(diagnostic), configuration)
        }
    }
}
pub(super) fn path(operation: &str, error: build_paths::Error) -> BuildError {
    match error {
        build_paths::Error::Limit {
            resource,
            maximum,
            observed,
        } => metadata::limit(resource, maximum, observed),
        build_paths::Error::Io(error) => toolchain(
            format!("Rava could not {operation} ({}).", error.kind()),
            "native build directory",
            "The output parent and private staging directory must remain accessible.",
            "Check the output parent directory and its permissions.",
        ),
        build_paths::Error::Changed => toolchain(
            format!("The directory changed while Rava tried to {operation}."),
            "native build directory",
            "Directory resolution preserves the same opened directory through canonical lookup.",
            "Retry with an unchanged output parent directory.",
        ),
        build_paths::Error::Invalid(detail) => toolchain(
            format!("Rava could not {operation}."),
            "native build directory",
            detail,
            "Use an existing output directory with a valid platform path.",
        ),
        build_paths::Error::Allocation => toolchain(
            "Rava could not reserve storage for the native build directory.",
            "native directory storage",
            "Directory resolution requires bounded path storage before preparing the build.",
            "Free host memory, then retry the build.",
        ),
    }
}

pub(super) fn publication(output: &std::path::Path, error: build_publication::Error) -> BuildError {
    use build_publication::Failure;
    let mapped = match error.failure {
        Failure::Io(failure) => crate::failure::io("E_OUTPUT", error.stage, output, failure),
        Failure::Invalid(detail) => crate::failure::output(
            error.stage,
            output,
            detail,
            "Check the selected output directory and the generated executable.",
        ),
        Failure::Changed => crate::failure::output(
            error.stage,
            output,
            "The selected native publication directory or executable changed.",
            "Retry the build with unchanged output and staging directories.",
        ),
        Failure::Allocation => metadata::Budget::new(0)
            .expect("empty metadata baseline")
            .allocation(),
        Failure::Limit { maximum, observed } => {
            metadata::limit("native publication metadata bytes", maximum, observed)
        }
    };
    if error.published {
        let mut diagnostic = mapped.diagnostic();
        diagnostic.notes.push(
            "The executable was published in the selected directory before this final identity check failed.".into(),
        );
        if let Some(explanation) = &mut diagnostic.explanation {
            explanation.fact(FactValue::External {
                operation: "publish native executable".into(),
                detail: "Create-only publication completed before final identity verification failed.".into(),
            }, None);
        }
        BuildError::from_diagnostic(diagnostic)
    } else {
        mapped
    }
}
