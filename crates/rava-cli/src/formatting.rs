//! Formatter publication for standalone files and manifest-mapped modules.
use super::*;
use rava_compiler::package::Package;
use rava_host::source_files::{self, Prepared};
use rava_tooling::{FormatOptions, FormatResult};
#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(0);

fn publication_error(path: &Path, error: source_files::Error) -> Diagnostic {
    use super::failures::{self, FormatFailure as F, FormatStage as S};
    let failure = match error.failure {
        source_files::Failure::Target => F::NotRegular,
        source_files::Failure::Changed => F::Changed,
        source_files::Failure::Io(error) => F::Io(error),
    };
    let mut diagnostic = failures::format(
        path,
        path,
        if error.stage == "inspect target" {
            S::Inspect
        } else {
            S::Publication(error.stage, error.published)
        },
        failure,
    );
    if let Some(cleanup) = error.cleanup {
        diagnostic.notes.push(format!(
            "The formatter temporary could not be removed: {cleanup}"
        ));
        diagnostic.explanation.as_mut().unwrap().fact(
            rava_source::diagnostic::FactValue::External {
                operation: "remove formatter temporary file".into(),
                detail: cleanup,
            },
            None,
        );
    }
    diagnostic
}
fn prepare(path: &Path, expected: &[u8], replacement: &[u8]) -> Result<Prepared, Diagnostic> {
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("source.rava");
    let temporary = format!(
        ".{file_name}.rava-format-{}-{}",
        std::process::id(),
        NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
    );
    Prepared::new(path, &temporary, expected, replacement).map_err(|e| publication_error(path, e))
}
fn atomic_replace(path: &Path, expected: &[u8], replacement: &[u8]) -> Result<(), Diagnostic> {
    prepare(path, expected, replacement)?
        .publish()
        .map_err(|e| publication_error(path, e))
}

fn render(
    path: &Path,
    source: &SourceSnapshot,
    check: bool,
    stdout: bool,
    json_output: bool,
) -> u8 {
    let FormatResult { text, changed } =
        match rava_tooling::format(source, FormatOptions::canonical()) {
            Ok(result) => result,
            Err(errors) => {
                report(Some(source), &errors, json_output);
                return 1;
            }
        };

    if stdout {
        if json_output {
            let value = json!({
                "success": true,
                "profile": "M07-01-format",
                "path": path,
                "changed": changed,
                "text": text,
            });
            return if write_stdout(&format!("{value}\n")).is_ok() {
                0
            } else {
                74
            };
        }
        return if write_stdout(&text).is_ok() { 0 } else { 74 };
    }

    if check {
        if json_output {
            let value = json!({
                "success": !changed,
                "diagnostics": if changed { vec![rava_diagnostics::diagnostic_json(&Sources::new([source]), &failures::format_required(path))] } else { vec![] },
                "profile": "M07-01-format",
                "path": path,
                "changed": changed,
            });
            if write_stdout(&format!("{value}\n")).is_err() {
                return 74;
            }
        } else if changed {
            report(Some(source), &[failures::format_required(path)], false);
        }
        return if changed { 1 } else { 0 };
    }

    let publication = if changed {
        atomic_replace(path, source.text().as_bytes(), text.as_bytes())
    } else {
        source_files::validate(path, source.text().as_bytes())
            .map_err(|e| publication_error(path, e))
    };
    if let Err(error) = publication {
        report(Some(source), &[error], json_output);
        return 1;
    }
    if json_output {
        let value = json!({
            "success": true,
            "profile": "M07-01-format",
            "path": path,
            "changed": changed,
        });
        if write_stdout(&format!("{value}\n")).is_err() {
            return 74;
        }
    }
    0
}

pub(super) fn execute_stdin(path: &Path) -> u8 {
    let mut store = SourceStore::default();
    let source = match store.add_reader(
        path.to_string_lossy().into_owned(),
        io::stdin().lock(),
        SourceLimit::default(),
    ) {
        Ok(source) => source,
        Err(error) => {
            report(None, &[error.diagnostic(&path.to_string_lossy())], false);
            return 1;
        }
    };
    match rava_tooling::format(&source, FormatOptions::canonical()) {
        Ok(result) => {
            if write_stdout(&result.text).is_ok() {
                0
            } else {
                74
            }
        }
        Err(errors) => {
            report(Some(&source), &errors, false);
            1
        }
    }
}

pub(super) fn execute_file(
    path: &Path,
    source: &SourceSnapshot,
    check: bool,
    stdout: bool,
    json_output: bool,
    context: &rava_compiler::standard::StandardContext,
) -> u8 {
    match context.source_for_path(path) {
        Ok(Some(verified)) if check || stdout => {
            return render(path, &verified, check, stdout, json_output);
        }
        Ok(Some(_)) => {
            report(Some(source), &[context.readonly_error(path)], json_output);
            return 1;
        }
        Err(error) => {
            report(Some(source), &[error], json_output);
            return 1;
        }
        Ok(None) => {}
    }
    render(path, source, check, stdout, json_output)
}

pub(super) fn execute_package(package: &Package, check: bool, json_output: bool) -> u8 {
    let mut changed = Vec::<PathBuf>::new();
    let mut prepared = Vec::new();

    for unit in package.modules.values().filter(|unit| unit.is_project()) {
        let path = package.root.join(&unit.path);
        let result = match rava_tooling::format(&unit.source, FormatOptions::canonical()) {
            Ok(result) => result,
            Err(errors) => {
                super::package::report_sources(&package.sources(), &errors, json_output);
                return 1;
            }
        };
        if result.changed {
            changed.push(path.clone());
        }
        prepared.push((path, unit.source.clone(), result));
    }

    if check {
        if json_output {
            let value = json!({
                "success": changed.is_empty(),
                "diagnostics": changed.iter().map(|path| rava_diagnostics::diagnostic_json(&Sources::default(), &failures::format_required(path))).collect::<Vec<_>>(),
                "profile": "M07-01-format",
                "changed": changed,
                "modules": package.modules.values().filter(|unit| unit.is_project()).count(),
            });
            if write_stdout(&format!("{value}\n")).is_err() {
                return 74;
            }
        } else {
            for path in &changed {
                report(None, &[failures::format_required(path)], false);
            }
        }
        return if changed.is_empty() { 0 } else { 1 };
    }

    // Prepare every replacement before publishing, including identity and metadata.
    let mut replacements = Vec::new();
    for (path, source, result) in prepared {
        if result.changed {
            match prepare(&path, source.text().as_bytes(), result.text.as_bytes()) {
                Ok(replacement) => replacements.push((path, source, replacement)),
                Err(error) => {
                    report(Some(&source), &[error], json_output);
                    return 1;
                }
            }
        } else if let Err(error) = source_files::validate(&path, source.text().as_bytes()) {
            report(
                Some(&source),
                &[publication_error(&path, error)],
                json_output,
            );
            return 1;
        }
    }
    let mut published: Vec<PathBuf> = Vec::new();
    for (path, source, replacement) in replacements {
        if let Err(error) = replacement.publish() {
            let mut error = publication_error(&path, error);
            for previous in &published {
                error
                    .notes
                    .push(format!("Already formatted: {}.", previous.display()));
                error.explanation.as_mut().unwrap().fact(
                    rava_source::diagnostic::FactValue::Publication {
                        target: previous.display().to_string(),
                        stage: "replace source file".into(),
                        published: true,
                    },
                    None,
                );
            }
            report(Some(&source), &[error], json_output);
            return 1;
        }
        published.push(path);
    }

    if json_output {
        let value = json!({
            "success": true,
            "profile": "M07-01-format",
            "changed": changed,
            "modules": package.modules.len(),
        });
        if write_stdout(&format!("{value}\n")).is_err() {
            return 74;
        }
    }
    0
}

#[cfg(test)]
mod publication_tests {
    use super::*;
    use rava_source::diagnostic::{FactValue, Reason};
    #[test]
    fn conflicts_and_failed_reservations_preserve_both_source_and_existing_temporary_files() {
        let root =
            std::env::temp_dir().join(format!("rava-format-evidence-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let path = root.join("source.rava");
        fs::write(&path, "newer source").unwrap();
        let changed = atomic_replace(&path, b"old source", b"formatted").unwrap_err();
        assert_eq!(
            changed.explanation.as_ref().unwrap().reason,
            Reason::FormatConflict
        );
        assert!(changed.explanation.unwrap().facts.iter().any(|f| matches!(
            f.value,
            FactValue::Publication {
                published: false,
                ..
            }
        )));
        assert_eq!(fs::read(&path).unwrap(), b"newer source");
        let collision = root.join(format!(
            ".source.rava.rava-format-{}-{}",
            std::process::id(),
            NEXT_TEMPORARY.load(Ordering::Relaxed)
        ));
        fs::write(&collision, "preexisting file").unwrap();
        let error = atomic_replace(&path, b"newer source", b"formatted").unwrap_err();
        error.explanation.as_ref().unwrap().validate().unwrap();
        assert_eq!(error.explanation.unwrap().reason, Reason::FormatIo);
        assert_eq!(fs::read(&collision).unwrap(), b"preexisting file");
        assert_eq!(fs::read(&path).unwrap(), b"newer source");
        fs::remove_file(&collision).unwrap();
        atomic_replace(&path, b"newer source", b"formatted").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"formatted");
        fs::remove_dir_all(root).unwrap();
    }
}
