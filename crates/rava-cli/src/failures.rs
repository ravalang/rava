//! Tool failures keep operation, input and publication evidence.
use rava_source::{
    Diagnostic,
    diagnostic::{Explanation, FactValue, Reason},
};
use std::{io, path::Path};
pub fn launch(path: &Path, error: &io::Error) -> Diagnostic {
    let mut e = Explanation::new(Reason::LaunchFailure);
    e.fact(
        FactValue::Process {
            stage: "launch".into(),
            failure: "start".into(),
            executable: path.display().to_string(),
            launched: false,
            exit_code: None,
            signal: None,
            detail_truncated: false,
        },
        None,
    );
    e.fact(
        FactValue::External {
            operation: "start native executable".into(),
            detail: error.to_string(),
        },
        None,
    );
    let mut d = Diagnostic::error(
        "E_EXECUTE",
        "Rava built the program, but could not start its executable.",
    )
    .explained(e);
    d.notes
        .push(format!("Executable: {}. {error}", path.display()));
    d.notes.push(
        "Check executable permissions and whether the output location allows programs to run."
            .into(),
    );
    d
}
#[derive(Clone, Copy, Debug)]
pub enum FormatStage {
    Inspect,
    Publication(&'static str, bool),
}
impl FormatStage {
    pub fn name(self) -> &'static str {
        match self {
            Self::Inspect => "inspect target",
            Self::Publication(stage, _) => stage,
        }
    }
}
pub enum FormatFailure {
    Io(io::Error),
    Changed,
    NotRegular,
}
pub fn format(
    path: &Path,
    target: &Path,
    stage: FormatStage,
    failure: FormatFailure,
) -> Diagnostic {
    let reason = match &failure {
        FormatFailure::Io(_) => Reason::FormatIo,
        FormatFailure::Changed => Reason::FormatConflict,
        FormatFailure::NotRegular => Reason::FormatTarget,
    };
    let mut e = Explanation::new(reason);
    e.fact(
        FactValue::Source {
            name: path.display().to_string(),
            byte_offset: None,
            byte_length: None,
        },
        None,
    );
    e.fact(
        FactValue::Publication {
            target: target.display().to_string(),
            stage: stage.name().into(),
            published: matches!(stage, FormatStage::Publication(_, true)),
        },
        None,
    );
    let (headline, help) = match failure {
        FormatFailure::Io(error) => {
            e.fact(
                FactValue::External {
                    operation: stage.name().into(),
                    detail: error.to_string(),
                },
                None,
            );
            (
                format!(
                    "Rava could not {} for `{}`.",
                    stage.name(),
                    target.display()
                ),
                format!("{}: {error}", path.display()),
            )
        }
        FormatFailure::Changed => {
            e.fact(
                FactValue::Requirement {
                    rule: "R068".into(),
                    detail: "The file must still match the source snapshot used for formatting."
                        .into(),
                },
                None,
            );
            (
                format!(
                    "`{}` changed while its formatted version was being prepared.",
                    target.display()
                ),
                "Run formatting again on the current file. This replacement was not published."
                    .into(),
            )
        }
        FormatFailure::NotRegular => {
            e.fact(
                FactValue::Requirement {
                    rule: "R068".into(),
                    detail: "In-place formatting requires a regular file with one hardlink and no symbolic link at the target path.".into(),
                },
                None,
            );
            (
                format!(
                    "Rava cannot replace `{}` as a single-link regular source file.",
                    target.display()
                ),
                "Use `--stdout` to obtain formatted text without replacing this path, or select a regular source file with one hardlink."
                    .into(),
            )
        }
    };
    let mut d = Diagnostic::error("E_IO", headline).explained(e);
    d.rule = Some("R068");
    d.notes.push(help);
    d
}
pub fn format_required(path: &Path) -> Diagnostic {
    let mut e = Explanation::new(Reason::FormatRequired);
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
            rule: "R068".into(),
            detail: "Source must use canonical Rava formatting for this check.".into(),
        },
        None,
    );
    let mut d = Diagnostic::error(
        "E_FORMAT",
        format!("`{}` needs formatting.", path.display()),
    )
    .explained(e);
    d.rule = Some("R068");
    d.notes.push(
        "Run `rava format FILE` with this source path to apply its canonical formatting.".into(),
    );
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn launch_and_non_file_targets_retain_the_failed_operation() {
        for (d, reason) in [
            (
                launch(
                    Path::new("program"),
                    &io::Error::from(io::ErrorKind::PermissionDenied),
                ),
                Reason::LaunchFailure,
            ),
            (
                format(
                    Path::new("folder"),
                    Path::new("folder"),
                    FormatStage::Inspect,
                    FormatFailure::NotRegular,
                ),
                Reason::FormatTarget,
            ),
        ] {
            let e = d.explanation.as_ref().unwrap();
            assert_eq!(e.reason, reason);
            e.validate().unwrap();
            assert!(!d.notes.is_empty());
            assert!(d.labels.is_empty());
        }
    }
}
