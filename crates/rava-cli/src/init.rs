//! The agreed two-file starter, validated before atomic project publication.
use rava_diagnostics::{Color, Sources};
use rava_host::project_creation::{self, Failure, PreparedProject};
use rava_source::{
    Diagnostic,
    diagnostic::{Explanation, FactValue, Reason},
};
use serde_json::{Value, json};
use std::{fmt::Write as _, io::Write, path::Path};

pub(crate) const APPLICATION: &str = "domain Application\n\ndef main() ret Int =\n  let scores be [10, 20, 30]\n  let total be from scores as score\n    keep those where score > 10\n    then calculate sum of score\n  return total\n";
const FILES: [&str; 2] = ["application.rava", "rava.toml"];

fn quoted(name: &str) -> String {
    let mut result = String::from("\"");
    for ch in name.chars() {
        match ch {
            '\\' => result.push_str("\\\\"),
            '"' => result.push_str("\\\""),
            ch if ch <= '\u{1f}' || ch == '\u{7f}' => {
                let _ = write!(result, "\\u{:04X}", ch as u32);
            }
            ch => result.push(ch),
        }
    }
    result.push('"');
    result
}
pub(crate) fn manifest(name: &str) -> String {
    format!(
        "[project]\nname = {}\nlanguage = \"{}\"\nunicode = \"16.0.0\"\nmarkdown = \"commonmark-0.31.2-safe\"\n\n[grants]\n\n[modules]\nApplication = \"application.rava\"\n",
        quoted(name),
        rava_core::LanguageProfile::CURRENT.language()
    )
}

fn admitted_manifest_size(name: &str) -> Option<usize> {
    let maximum = rava_compiler::package::MAX_PACKAGE_BYTES
        .min(rava_source::SourceLimit::default().max_bytes)
        .checked_sub(APPLICATION.len())?;
    if name.len() > maximum {
        return None;
    }
    let mut size = manifest("").len();
    for byte in name.bytes() {
        let width = match byte {
            0..=0x1f | 0x7f => 6,
            b'"' | b'\\' => 2,
            _ => 1,
        };
        size = size.checked_add(width)?;
        if size > maximum {
            return None;
        }
    }
    Some(size)
}

struct Receipt {
    directory: String,
    name: Option<String>,
    published: bool,
    stage: &'static str,
    diagnostics: Vec<Diagnostic>,
}
impl Receipt {
    fn json(&self) -> Value {
        json!({"schema":"rava.init","version":1,
            "status":if self.diagnostics.is_empty() {"created"} else {"failed"},
            "published":self.published,"directory":self.directory,"name":self.name,
            "files":if self.published {FILES.to_vec()} else {vec![]},"stage":self.stage,
            "diagnostics":self.diagnostics.iter().map(|d|rava_diagnostics::diagnostic_json(&Sources::default(),d)).collect::<Vec<_>>()})
    }
}
fn diagnostic(
    directory: &Path,
    stage: &'static str,
    published: bool,
    reason: Reason,
    detail: String,
) -> Diagnostic {
    let mut explanation = Explanation::new(reason);
    explanation.fact(
        FactValue::Source {
            name: directory.display().to_string(),
            byte_offset: None,
            byte_length: None,
        },
        None,
    );
    explanation.fact(
        FactValue::Publication {
            target: directory.display().to_string(),
            stage: stage.into(),
            published,
        },
        None,
    );
    if reason == Reason::InitIo {
        explanation.fact(
            FactValue::External {
                operation: format!("project creation: {stage}"),
                detail: detail.clone(),
            },
            None,
        );
    } else {
        explanation.fact(
            FactValue::Requirement {
                rule: "R072".into(),
                detail: detail.clone(),
            },
            None,
        );
    }
    Diagnostic::error("E_INIT", detail).explained(explanation)
}
fn publication_diagnostic(directory: &Path, failure: project_creation::Error) -> Diagnostic {
    let (reason, detail) = match failure.failure {
        Failure::Target => (Reason::InitTarget, "Project creation requires an absent ordinary destination leaf and the exact two-file template.".into()),
        Failure::Changed => (Reason::InitConflict, "The selected parent or staged project changed before publication.".into()),
        // Selection opens the parent folder, which must already exist (Design 69, decision 4).
        Failure::Io(error) if failure.stage == "selection" && error.kind() == std::io::ErrorKind::NotFound => {
            let parent = directory.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
            (Reason::InitIo, format!("The folder `{}` does not exist. Create it first, or choose a destination in an existing folder.", parent.display()))
        }
        Failure::Io(error) => (Reason::InitIo, format!("Project creation could not complete {}: {error}", failure.stage)),
    };
    let mut result = diagnostic(directory, failure.stage, failure.published, reason, detail);
    if let Some(cleanup) = failure.cleanup {
        result.notes.push(format!(
            "The staging path was preserved for inspection: {cleanup}"
        ));
    }
    result
}

fn create(directory: &Path, supplied_name: Option<&str>) -> Receipt {
    let mut receipt = Receipt {
        directory: directory.display().to_string(),
        name: None,
        published: false,
        stage: "selection",
        diagnostics: vec![],
    };
    let chosen = supplied_name.or_else(|| directory.file_name().and_then(|name| name.to_str()));
    let Some(name) = chosen.filter(|name| !name.trim().is_empty() && !name.contains('\0')) else {
        receipt.diagnostics.push(diagnostic(directory, "selection", false, Reason::InitTarget,
            "Supply --name with a nonempty UTF-8 project name without a zero byte when the destination basename cannot provide one.".into()));
        return receipt;
    };
    if admitted_manifest_size(name).is_none() {
        receipt.diagnostics.push(diagnostic(directory, "selection", false, Reason::InitValidation,
            format!("The escaped project manifest and starter source exceed the existing {}-byte package/source limit.", rava_compiler::package::MAX_PACKAGE_BYTES)));
        return receipt;
    }
    receipt.name = Some(name.to_owned());
    let manifest = manifest(name);
    // SourceStore applies the same source-size admission as ordinary checking.
    let mut store = rava_source::SourceStore::default();
    let source = match store.add(
        "rava.toml",
        manifest.as_bytes(),
        rava_source::SourceLimit::default(),
    ) {
        Ok(source) => source,
        Err(error) => {
            receipt.diagnostics.push(diagnostic(
                directory,
                "selection",
                false,
                Reason::InitValidation,
                error.to_string(),
            ));
            return receipt;
        }
    };
    if let Err(error) = rava_compiler::package::manifest::Manifest::parse(&source) {
        receipt.diagnostics.push(diagnostic(
            directory,
            "selection",
            false,
            Reason::InitValidation,
            format!(
                "The selected project name does not form an accepted manifest: {}",
                error.message
            ),
        ));
        return receipt;
    }
    let prepared = match PreparedProject::prepare(
        directory,
        &[
            ("application.rava", APPLICATION.as_bytes()),
            ("rava.toml", manifest.as_bytes()),
        ],
    ) {
        Ok(prepared) => prepared,
        Err(error) => {
            receipt.stage = error.stage;
            receipt
                .diagnostics
                .push(publication_diagnostic(directory, error));
            return receipt;
        }
    };
    receipt.stage = "validation";
    let validation =
        rava_compiler::package::Package::load(&prepared.staging_path().join("rava.toml"))
            .map_err(|error| error.diagnostics)
            .and_then(|package| package.compile(None).map(|_| ()));
    if let Err(errors) = validation {
        for error in errors {
            receipt.diagnostics.push(diagnostic(
                directory,
                "validation",
                false,
                Reason::InitValidation,
                format!(
                    "The staged project did not pass compiler validation ({}): {}",
                    error.code, error.message
                ),
            ));
        }
        if let Err(error) = prepared.abort() {
            receipt
                .diagnostics
                .push(publication_diagnostic(directory, error));
        }
        return receipt;
    }
    match prepared.publish() {
        Ok(()) => {
            receipt.published = true;
            receipt.stage = "complete";
        }
        Err(error) => {
            receipt.published = error.published;
            receipt.stage = error.stage;
            receipt
                .diagnostics
                .push(publication_diagnostic(directory, error));
        }
    }
    receipt
}

fn shell_path(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

pub(crate) fn run(
    directory: &Path,
    name: Option<&str>,
    json_output: bool,
    color: Color,
    mut output: &mut dyn Write,
    mut errors: &mut dyn Write,
) -> u8 {
    let mut receipt = create(directory, name);
    let failed = !receipt.diagnostics.is_empty();
    let text = if json_output {
        format!("{}\n", receipt.json())
    } else if failed {
        let text = receipt
            .diagnostics
            .iter()
            .map(|diagnostic| {
                rava_diagnostics::human(diagnostic, &Sources::default(), color.stderr())
            })
            .collect::<String>();
        return if rava_source::diagnostic::output::write_all(&mut errors, text.as_bytes()).is_ok() {
            1
        } else {
            74
        };
    } else {
        format!(
            "Created {}\nCreated {}\n\nCheck: rava check --manifest {}\nRun: rava run --manifest {}\n",
            directory.join("application.rava").display(),
            directory.join("rava.toml").display(),
            shell_path(&directory.join("rava.toml")),
            shell_path(&directory.join("rava.toml"))
        )
    };
    match rava_source::diagnostic::output::write_all(&mut output, text.as_bytes()) {
        Ok(()) => u8::from(failed),
        Err(error) => {
            let mut diagnostic = error.diagnostic();
            diagnostic.explanation.as_mut().unwrap().fact(
                FactValue::Publication {
                    target: directory.display().to_string(),
                    stage: "output".into(),
                    published: receipt.published,
                },
                None,
            );
            receipt.stage = "output";
            receipt.diagnostics.push(diagnostic);
            let fallback = if json_output {
                format!("{}\n", receipt.json())
            } else {
                receipt
                    .diagnostics
                    .iter()
                    .map(|d| rava_diagnostics::human(d, &Sources::default(), color.stderr()))
                    .collect::<String>()
            };
            let _ = rava_source::diagnostic::output::write_all(&mut errors, fallback.as_bytes());
            74
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs, io,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "ci-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn exact_template_and_escaped_name_compile_before_publication() {
        let temp = Temp::new();
        let destination = temp.0.join("project");
        let name = "Exact \"name\" \\ newline\n tab\t DEL\u{7f} café";
        let mut output = vec![];
        let mut errors = vec![];
        assert_eq!(
            run(
                &destination,
                Some(name),
                true,
                Color::Never,
                &mut output,
                &mut errors
            ),
            0
        );
        assert!(errors.is_empty());
        let receipt: Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(receipt["name"], name);
        assert_eq!(receipt["status"], "created");
        assert_eq!(receipt["published"], true);
        assert_eq!(receipt["files"], json!(FILES));
        assert_eq!(receipt["stage"], "complete");
        assert_eq!(
            fs::read_to_string(destination.join("application.rava")).unwrap(),
            APPLICATION
        );
        assert_eq!(APPLICATION.lines().count(), 8);
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 2);
        let package =
            rava_compiler::package::Package::load(&destination.join("rava.toml")).unwrap();
        assert!(package.compile(None).is_ok());
    }
    #[test]
    fn invalid_defaults_fail_without_creating_a_stage_and_explicit_name_accepts_non_utf8_path() {
        use std::os::unix::ffi::OsStringExt;
        let temp = Temp::new();
        let destination = temp.0.join(std::ffi::OsString::from_vec(vec![0xff]));
        let receipt = create(&destination, None);
        assert!(!receipt.published);
        assert_eq!(receipt.stage, "selection");
        assert!(receipt.name.is_none());
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 0);
        // The explicit name satisfies Rava's naming contract. The filesystem
        // still decides whether it can represent the destination's raw bytes.
        let probe = temp.0.join(std::ffi::OsString::from_vec(vec![0xfe]));
        let filesystem = fs::create_dir(&probe);
        let explicit = create(&destination, Some("explicit"));
        match filesystem {
            Ok(()) => {
                fs::remove_dir(&probe).unwrap();
                assert!(explicit.published);
                assert!(explicit.diagnostics.is_empty());
            }
            Err(error) => {
                assert!(!explicit.published);
                assert_eq!(explicit.stage, "publication");
                assert_eq!(explicit.diagnostics.len(), 1);
                let diagnostic = &explicit.diagnostics[0];
                assert_eq!(
                    diagnostic.explanation.as_ref().unwrap().reason,
                    Reason::InitIo
                );
                assert!(diagnostic.message.contains(&error.to_string()));
                assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 0);
            }
        }
        for name in ["", " \n", "zero\0byte"] {
            assert!(!create(&temp.0.join("invalid"), Some(name)).published);
        }
    }
    #[test]
    fn output_failure_preserves_the_complete_project_and_reports_publication() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let temp = Temp::new();
        let destination = temp.0.join("project");
        let mut errors = vec![];
        assert_eq!(
            run(
                &destination,
                None,
                true,
                Color::Never,
                &mut Broken,
                &mut errors
            ),
            74
        );
        assert_eq!(fs::read_dir(destination).unwrap().count(), 2);
        let receipt: Value = serde_json::from_slice(&errors).unwrap();
        assert_eq!(receipt["published"], true);
        assert_eq!(receipt["stage"], "output");
        assert_eq!(receipt["status"], "failed");
    }
    #[test]
    fn failure_receipt_has_no_final_files() {
        let temp = Temp::new();
        let mut output = vec![];
        assert_eq!(
            run(&temp.0, None, true, Color::Never, &mut output, &mut vec![]),
            1
        );
        let receipt: Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(receipt["files"], json!([]));
        assert_eq!(receipt["published"], false);
        assert_eq!(receipt["status"], "failed");
    }
    #[test]
    fn publication_failures_retain_their_reason_and_actual_publication_state() {
        let temp = Temp::new();
        let destination = temp.0.join("project");
        for published in [false, true] {
            for (failure, reason) in [
                (Failure::Target, Reason::InitTarget),
                (Failure::Changed, Reason::InitConflict),
                (
                    Failure::Io(io::ErrorKind::PermissionDenied.into()),
                    Reason::InitIo,
                ),
            ] {
                let diagnostic = publication_diagnostic(
                    &destination,
                    project_creation::Error {
                        failure,
                        stage: "publication",
                        published,
                        cleanup: Some("retained stage".into()),
                    },
                );
                assert_eq!(diagnostic.code, "E_INIT");
                assert_eq!(diagnostic.notes.len(), 1);
                let explanation = diagnostic.explanation.as_ref().unwrap();
                explanation.validate().unwrap();
                assert_eq!(explanation.reason, reason);
                assert!(explanation.facts.iter().any(|fact| matches!(
                    &fact.value,
                    FactValue::Publication { target, stage, published: actual }
                        if target == &destination.display().to_string()
                            && stage == "publication" && *actual == published
                )));
            }
        }
        // A missing parent exercises the real filesystem failure through create.
        let receipt = create(&temp.0.join("missing").join("project"), None);
        assert!(!receipt.published);
        assert_eq!(receipt.diagnostics.len(), 1);
        assert_eq!(
            receipt.diagnostics[0].explanation.as_ref().unwrap().reason,
            Reason::InitIo
        );
        // The message names the missing folder and what to do.
        assert_eq!(
            &*receipt.diagnostics[0].message,
            format!(
                "The folder `{}` does not exist. Create it first, or choose a destination in an existing folder.",
                temp.0.join("missing").display()
            )
        );
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 0);
    }
    #[test]
    fn escaped_name_size_is_admitted_before_copying_or_staging() {
        for name in ["plain", "quote\"slash\\", "control\u{1f}\u{7f}é"] {
            assert_eq!(admitted_manifest_size(name), Some(manifest(name).len()));
        }
        let temp = Temp::new();
        let name = "\u{1f}".repeat(rava_compiler::package::MAX_PACKAGE_BYTES / 6 + 1);
        assert!(admitted_manifest_size(&name).is_none());
        let receipt = create(&temp.0.join("project"), Some(&name));
        assert!(!receipt.published);
        assert!(receipt.name.is_none());
        assert_eq!(receipt.stage, "selection");
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 0);
    }
}
