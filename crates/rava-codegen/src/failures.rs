//! Native build failures retain their stage, input, status and bounded tool detail.
use rava_source::{
    Diagnostic, Label, Severity, Span,
    diagnostic::{Explanation, FactValue, Reason},
};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct BuildError {
    pub code: &'static str,
    pub message: String,
    diagnostic: Box<Diagnostic>,
}
impl BuildError {
    pub(crate) fn from_diagnostic(diagnostic: Diagnostic) -> Self {
        Self {
            code: diagnostic.code,
            message: diagnostic.message.to_string(),
            diagnostic: Box::new(diagnostic),
        }
    }
    pub fn diagnostic(&self) -> Diagnostic {
        self.diagnostic.as_ref().clone()
    }
}
impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.message.fmt(f)
    }
}
impl std::error::Error for BuildError {}
fn finish(
    code: &'static str,
    message: impl Into<String>,
    e: Explanation,
    span: Option<Span>,
    notes: Vec<String>,
) -> BuildError {
    let mut d = Diagnostic::error(code, message).explained(e);
    d.rule = Some("R073");
    if let Some(span) = span {
        d.labels.push(Label {
            span,
            message: String::new(),
            primary: true,
        });
    }
    d.notes = notes;
    BuildError::from_diagnostic(d)
}
pub(crate) fn limit(
    resource: &str,
    maximum: usize,
    observed: Option<usize>,
    span: Option<Span>,
) -> BuildError {
    let mut e = Explanation::new(Reason::BackendLimit);
    e.fact(FactValue::Operation("generate native code".into()), span);
    e.fact(
        FactValue::Budget {
            name: resource.into(),
            maximum: Some(maximum as u64),
            observed: observed.map(|v| v as u64),
        },
        span,
    );
    let demand = observed.map_or_else(String::new, |n| format!(" The current demand is {n}."));
    finish(
        "E_LIMIT",
        format!("Generating this program exceeds the {resource} limit of {maximum}.{demand}"),
        e,
        span,
        vec![
            "Split the generated expansion into smaller functions or reduce repeated literal data."
                .into(),
        ],
    )
}
#[derive(Clone, Copy, Debug)]
pub(crate) enum InternalCheck {
    Snapshot,
    Locate,
    Encode,
}
impl InternalCheck {
    fn operation(self) -> &'static str {
        match self {
            Self::Snapshot => "find original source snapshots",
            Self::Locate => "locate native source evidence",
            Self::Encode => "encode native source evidence",
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Snapshot => "native_source_snapshot",
            Self::Locate => "native_source_location",
            Self::Encode => "native_source_encoding",
        }
    }
}
pub(crate) fn internal(
    check: InternalCheck,
    detail: impl Into<String>,
    span: Option<Span>,
) -> BuildError {
    let stage = check.operation();
    let detail = detail.into();
    let mut e = Explanation::new(Reason::CoreVerification);
    e.fact(
        FactValue::Invariant {
            phase: "native generation".into(),
            check: check.id().into(),
            subject: None,
            expected: None,
            observed: Some(detail.clone()),
        },
        span,
    );
    e.fact(
        FactValue::Requirement {
            rule: "R071".into(),
            detail: "Native diagnostic sites preserve the original source snapshots and ranges."
                .into(),
        },
        span,
    );
    e.fact(FactValue::Operation(stage.into()), span);
    e.fact(
        FactValue::External {
            operation: stage.into(),
            detail: detail.clone(),
        },
        span,
    );
    finish(
        "E_CORE",
        format!("Rava could not {stage}."),
        e,
        span,
        vec![
            detail,
            "Keep this program and report the failure to the Rava compiler project.".into(),
        ],
    )
}
pub(crate) fn io(
    code: &'static str,
    operation: &str,
    path: &Path,
    error: impl std::fmt::Display,
) -> BuildError {
    let detail = error.to_string();
    let mut e = Explanation::new(Reason::BackendIo);
    e.fact(FactValue::Operation(operation.into()), None);
    e.fact(
        FactValue::Source {
            name: path.display().to_string(),
            byte_offset: None,
            byte_length: None,
        },
        None,
    );
    e.fact(
        FactValue::External {
            operation: operation.into(),
            detail: detail.clone(),
        },
        None,
    );
    finish(
        code,
        format!("Rava could not {operation} `{}`.", path.display()),
        e,
        None,
        vec![detail],
    )
}
pub(crate) fn output(operation: &str, path: &Path, requirement: &str, help: &str) -> BuildError {
    let mut e = Explanation::new(Reason::BackendOutput);
    e.fact(FactValue::Operation(operation.into()), None);
    e.fact(
        FactValue::Source {
            name: path.display().to_string(),
            byte_offset: None,
            byte_length: None,
        },
        None,
    );
    e.fact(
        FactValue::Requirement {
            rule: "R073".into(),
            detail: requirement.into(),
        },
        None,
    );
    finish(
        "E_OUTPUT",
        requirement,
        e,
        None,
        vec![format!("Output: `{}`.", path.display()), help.into()],
    )
}
pub(crate) fn toolchain(name: &str, requirement: &str, help: &str) -> BuildError {
    let mut e = Explanation::new(Reason::BackendToolchain);
    e.fact(
        FactValue::Name {
            spelling: name.into(),
            namespace: "toolchain setting".into(),
        },
        None,
    );
    e.fact(
        FactValue::Requirement {
            rule: "R073".into(),
            detail: requirement.into(),
        },
        None,
    );
    finish("E_TOOLCHAIN", requirement, e, None, vec![help.into()])
}
#[derive(Clone, Copy, Debug)]
pub(crate) enum Stage {
    Compile,
    Link,
}
impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Self::Compile => "compile native code",
            Self::Link => "link native executable",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolFailure {
    Start,
    Exit,
    Capture,
    Wait,
}
impl ToolFailure {
    fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Exit => "exit",
            Self::Capture => "capture",
            Self::Wait => "wait",
        }
    }
}
pub(crate) fn process(
    stage: Stage,
    executable: &std::ffi::OsStr,
    failure: ToolFailure,
    status: Option<std::process::ExitStatus>,
    detail: &str,
    truncated: bool,
) -> BuildError {
    let program = executable.to_string_lossy();
    #[cfg(unix)]
    let signal = {
        use std::os::unix::process::ExitStatusExt;
        status.and_then(|s| s.signal())
    };
    #[cfg(not(unix))]
    let signal: Option<i32> = None;
    let code = status.and_then(|s| s.code());
    let launched = failure != ToolFailure::Start;
    let truncated = truncated || detail.chars().count() > rava_diagnostics::MAX_FIELD;
    let detail: String = detail.chars().take(rava_diagnostics::MAX_FIELD).collect();
    let mut e = Explanation::new(Reason::BackendTool);
    e.fact(
        FactValue::Process {
            stage: stage.name().into(),
            failure: failure.name().into(),
            executable: program.to_string(),
            launched,
            exit_code: code,
            signal,
            detail_truncated: truncated,
        },
        None,
    );
    e.fact(
        FactValue::External {
            operation: stage.name().into(),
            detail: detail.clone(),
        },
        None,
    );
    let headline = if !launched {
        format!("Rava could not start `{program}` to {}.", stage.name())
    } else if failure == ToolFailure::Capture {
        format!("Rava could not read the error output from `{program}`.")
    } else if failure == ToolFailure::Wait {
        format!("Rava could not collect the exit status from `{program}`.")
    } else if let Some(signal) = signal {
        format!(
            "`{program}` was stopped by signal {signal} while trying to {}.",
            stage.name()
        )
    } else if let Some(code) = code {
        format!(
            "`{program}` could not {} (exit status {code}).",
            stage.name()
        )
    } else {
        format!(
            "Rava could not collect the result of `{program}` while trying to {}.",
            stage.name()
        )
    };
    let help = match stage {
        Stage::Compile => {
            "Check that RAVA_CLANG selects a Clang toolchain that supports this platform and the generated LLVM IR."
        }
        Stage::Link => {
            "Check the linker toolchain and that RAVA_RUNTIME_LIB selects the runtime archive built with this Rava compiler."
        }
    };
    finish("E_TOOLCHAIN", headline, e, None, vec![help.into()])
}
pub(crate) fn cleanup(path: &Path, error: std::io::Error) -> Diagnostic {
    let mut d = io("E_OUTPUT", "remove temporary build files from", path, error).diagnostic();
    d.severity = Severity::Warning;
    d.explanation.as_mut().expect("cleanup evidence").reason = Reason::CleanupFailure;
    d.explanation.as_mut().expect("cleanup evidence").family = Reason::CleanupFailure.family();
    d
}

pub(crate) fn interrupted() -> BuildError {
    let mut explanation = Explanation::new(Reason::TestInterrupted);
    explanation.fact(
        FactValue::Requirement {
            rule: "test preparation".into(),
            detail: "The caller cancelled preparation before test execution.".into(),
        },
        None,
    );
    BuildError::from_diagnostic(
        Diagnostic::error("E_TEST", "Test preparation was interrupted.").explained(explanation),
    )
}

pub(crate) fn preparation(
    stage: Stage,
    executable: &std::ffi::OsStr,
    report: &rava_host::test_process::ToolReport,
) -> BuildError {
    let mut result = if report.cancelled {
        interrupted()
    } else {
        BuildError::from_diagnostic(
            Diagnostic::error(
                "E_TOOLCHAIN",
                format!("Rava could not {} during test preparation.", stage.name()),
            )
            .explained(Explanation::new(Reason::BackendTool)),
        )
    };
    let stderr = String::from_utf8_lossy(&report.stderr.prefix);
    let explanation = result.diagnostic.explanation.as_mut().unwrap();
    explanation.fact(
        FactValue::Process {
            stage: stage.name().into(),
            failure: if report.cancelled {
                "cancelled"
            } else {
                "preparation"
            }
            .into(),
            executable: executable.to_string_lossy().into_owned(),
            launched: report.spawned,
            exit_code: report.exit_code,
            signal: report.signal,
            detail_truncated: report.stderr.exceeded
                || stderr.chars().count() > rava_diagnostics::MAX_FIELD,
        },
        None,
    );
    {
        explanation.fact(
            FactValue::External {
                operation: stage.name().into(),
                detail: stderr.chars().take(rava_diagnostics::MAX_FIELD).collect(),
            },
            None,
        );
    }
    if let Some(fault) = &report.fault {
        result
            .diagnostic
            .notes
            .push(format!("Preparation tool: {fault:?}."));
    }
    if report.spawned && (!report.settlement.leader_reaped || !report.settlement.group_absent) {
        result
            .diagnostic
            .notes
            .push("The preparation process group could not be fully settled.".into());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_toolchain_and_cleanup_failures_keep_distinct_status_and_evidence() {
        for (d, reason) in [
            (
                io(
                    "E_OUTPUT",
                    "reserve executable",
                    Path::new("program"),
                    "permission denied",
                )
                .diagnostic(),
                Reason::BackendIo,
            ),
            (
                toolchain(
                    "RAVA_RUNTIME_LIB",
                    "The runtime archive must exist.",
                    "Build the matching runtime.",
                )
                .diagnostic(),
                Reason::BackendToolchain,
            ),
            (
                cleanup(
                    Path::new("temporary"),
                    std::io::Error::from(std::io::ErrorKind::PermissionDenied),
                ),
                Reason::CleanupFailure,
            ),
        ] {
            let e = d.explanation.as_ref().unwrap();
            assert_eq!(e.reason, reason);
            e.validate().unwrap();
            assert_eq!(
                d.severity == Severity::Warning,
                reason == Reason::CleanupFailure
            );
            assert!(!d.notes.is_empty());
        }
    }
}
