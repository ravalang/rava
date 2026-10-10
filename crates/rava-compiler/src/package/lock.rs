//! Explicit, conflict-aware publication retains the publication stage.
use super::*;
pub(crate) mod v3;
use serde_json::Value;
use std::io::Read;
const MAX_LOCK_BYTES: usize = 4 * 1024 * 1024;
fn publication(path: &Path, stage: &str, error: impl std::fmt::Display) -> Diagnostic {
    publication_at(
        path,
        stage,
        stage == "synchronize lock directory",
        stage == "recheck package source",
        error,
    )
}
fn publication_at(
    path: &Path,
    stage: &str,
    published: bool,
    conflict: bool,
    error: impl std::fmt::Display,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::LockPublication);
    d::source(&mut e, path, None);
    e.fact(
        FactValue::Publication {
            target: path.display().to_string(),
            stage: stage.into(),
            published,
        },
        None,
    );
    let detail = error.to_string();
    e.fact(
        FactValue::External {
            operation: stage.into(),
            detail: detail.clone(),
        },
        None,
    );
    let message = if published {
        "The new lock was published, but its directory could not be synchronized.".into()
    } else {
        format!("Rava could not {stage}.")
    };
    let code = if conflict {
        "E_LOCK_CONFLICT"
    } else {
        "E_LOCK"
    };
    d::finish(code, "R066", message, None, e, detail)
}
fn conflict(
    path: &Path,
    source: &Path,
    stage: &str,
    detail: &str,
    span: Option<Span>,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::LockConflict);
    d::source(&mut e, source, span);
    e.fact(
        FactValue::Publication {
            target: path.display().to_string(),
            stage: stage.into(),
            published: false,
        },
        span,
    );
    d::requirement(&mut e, "R066", detail, span);
    d::finish(
        "E_LOCK_CONFLICT",
        "R066",
        detail,
        span,
        e,
        format!(
            "Affected input: `{}`. Review it before running rava lock again. This attempt did not publish a new lock.",
            source.display()
        ),
    )
}
fn host_publication(
    path: &Path,
    error: rava_host::source_files::lock::Error<Diagnostic>,
) -> Diagnostic {
    use rava_host::source_files::lock::Failure;
    let mut diagnostic = match error.failure {
        Failure::Validation(diagnostic) => diagnostic,
        failure => {
            let detail = match failure {
                Failure::Changed => "A retained publication input changed.".to_owned(),
                Failure::Target => "The selected lock target is unavailable.".to_owned(),
                Failure::Limit => "Lock publication exceeded its bounded allowance.".to_owned(),
                Failure::Io(error) => error.to_string(),
                Failure::Validation(_) => unreachable!(),
            };
            if error.stage.starts_with("reserve")
                || error.stage.starts_with("recheck")
                || error.stage == "inspect lock guard"
            {
                conflict(path, path, error.stage, &detail, None)
            } else {
                publication_at(path, error.stage, error.published, false, detail)
            }
        }
    };
    if let Some(detail) = error.cleanup {
        let detail = format!("The pending lock could not be removed: {detail}");
        diagnostic.notes.push(detail.clone());
        if let Some(explanation) = diagnostic.explanation.as_mut() {
            explanation.fact(
                FactValue::External {
                    operation: "remove pending lock".into(),
                    detail,
                },
                None,
            );
        }
    }
    diagnostic
}
fn lock_limit(path: &Path, observed: u64) -> Diagnostic {
    let mut error = d::limit("lock bytes", MAX_LOCK_BYTES as u64, observed, None);
    error.code = "E_LOCK";
    d::source(error.explanation.as_mut().unwrap(), path, None);
    error
}
impl Package {
    fn read_lock(&self) -> Result<Option<Vec<u8>>, Diagnostic> {
        let path = self.root.join("rava.lock");
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(d::io("E_LOCK", "inspect lock", &path, e, None)),
            Ok(metadata) => {
                if !metadata.is_file() || metadata.file_type().is_symlink() {
                    let mut e = Explanation::new(Reason::LockFile);
                    d::source(&mut e, &path, None);
                    d::requirement(
                        &mut e,
                        "R066",
                        "A package lock must be a regular file, with no symbolic link at the lock path.",
                        None,
                    );
                    return Err(d::finish(
                        "E_LOCK",
                        "R066",
                        "The lock path does not contain a regular lock file.",
                        None,
                        e,
                        "Inspect rava.lock and place a regular lock file at that path.",
                    ));
                }
                if metadata.len() > MAX_LOCK_BYTES as u64 {
                    return Err(lock_limit(&path, metadata.len()));
                }
                let mut bytes = Vec::new();
                let file = open_regular(&path, &metadata)
                    .map_err(|e| d::input("E_LOCK", "open lock", &path, e, None))?;
                file.take(MAX_LOCK_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| d::io("E_LOCK", "read lock", &path, e, None))?;
                if bytes.len() > MAX_LOCK_BYTES {
                    return Err(lock_limit(&path, bytes.len() as u64));
                }
                Ok(Some(bytes))
            }
        }
    }
    pub fn check_lock(&self, data: &Value, required: bool) -> Result<(), Diagnostic> {
        self.manifest.require_project_graph(&self.manifest_source)?;
        let path = self.root.join("rava.lock");
        match self.read_lock()? {
            None if required => {
                let mut e = Explanation::new(Reason::LockMissing);
                d::source(&mut e, &path, None);
                d::requirement(
                    &mut e,
                    "R066",
                    "--locked requires a lock matching the current package.",
                    None,
                );
                Err(d::finish(
                    "E_LOCK_MISSING",
                    "R066",
                    "This package has no rava.lock for --locked to check.",
                    None,
                    e,
                    "Create it explicitly with rava lock --manifest PATH, then run the locked command again.",
                ))
            }
            None => Ok(()),
            Some(bytes) => {
                let current: Value = serde_json::from_slice(&bytes).map_err(|error| {
                    let mut e = Explanation::new(Reason::LockSyntax);
                    d::source(&mut e, &path, None);
                    e.fact(FactValue::External { operation: "parse lock JSON".into(), detail: error.to_string() }, None);
                    d::finish("E_LOCK", "R066", "Rava could not read this lock as JSON.", None, e, format!("{error}. Review rava.lock or regenerate it explicitly with rava lock --manifest PATH."))
                })?;
                // Missing lock fields retain the whole-lock mismatch diagnostic.
                // A declared schema must be one this compiler understands.
                if let Some(version) = current.get("lock_version")
                    && !matches!(version.as_u64(), Some(1 | 2))
                {
                    return Err(d::path(
                        "E_LOCK",
                        "lock schema",
                        &path,
                        "This lock uses an unsupported schema. This compiler reads lock schemas 1 and 2.",
                        None,
                        None,
                    ));
                }
                if current != *data {
                    let mut changed = Vec::new();
                    if let (Some(old), Some(new)) = (current.as_object(), data.as_object()) {
                        for key in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
                            if old.get(key) == new.get(key) {
                                continue;
                            }
                            if key == "modules" {
                                let a = old.get(key).and_then(Value::as_object);
                                let b = new.get(key).and_then(Value::as_object);
                                let names = a
                                    .into_iter()
                                    .flat_map(|m| m.keys())
                                    .chain(b.into_iter().flat_map(|m| m.keys()))
                                    .collect::<BTreeSet<_>>();
                                for name in names {
                                    if a.and_then(|m| m.get(name)) != b.and_then(|m| m.get(name)) {
                                        changed.push(format!("module {name}"));
                                    }
                                }
                            } else {
                                changed.push(key.clone());
                            }
                        }
                    } else {
                        changed.push("lock structure".into());
                    }
                    let mut e = Explanation::new(Reason::LockStale);
                    d::source(&mut e, &path, None);
                    e.fact(
                        FactValue::Alternatives {
                            namespace: "changed lock input".into(),
                            owner: Some("rava.lock".into()),
                            names: changed.iter().take(256).cloned().collect(),
                        },
                        None,
                    );
                    d::requirement(
                        &mut e,
                        "R066",
                        "The lock must match the current manifest, sources, interfaces and dependency graph.",
                        None,
                    );
                    return Err(d::finish(
                        "E_LOCK_STALE",
                        "R066",
                        "rava.lock describes different package inputs.",
                        None,
                        e,
                        format!(
                            "Changed: {}. Review these inputs, then refresh explicitly with rava lock --manifest PATH.",
                            changed
                                .iter()
                                .take(12)
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    ));
                }
                Ok(())
            }
        }
    }
    pub fn write_lock(&self, data: &Value) -> Result<(), Diagnostic> {
        self.manifest.require_project_graph(&self.manifest_source)?;
        let path = self.root.join("rava.lock");
        let bytes = format!(
            "{}\n",
            serde_json::to_string_pretty(data).map_err(|error| publication(
                &path,
                "encode lock data",
                error
            ))?
        );
        if bytes.len() > MAX_LOCK_BYTES {
            return Err(lock_limit(&path, bytes.len() as u64));
        }
        rava_host::source_files::lock::publish_current(
            &self.root,
            MAX_LOCK_BYTES,
            bytes.as_bytes(),
            || self.recheck_lock_sources(&path),
        )
        .map_err(|error| host_publication(&path, error))
    }
    fn recheck_lock_sources(&self, path: &Path) -> Result<(), Diagnostic> {
        if !self.manifest.standard.is_empty() {
            self.standard_context.load(&self.manifest.standard, None)?;
        }
        let project_sources = std::iter::once(self.manifest_source.clone())
            .chain(self.project_modules().map(|unit| unit.source.clone()));
        for source in project_sources {
            let mut observed = Vec::new();
            let checked = |error| {
                let mut error = publication(path, "recheck package source", error);
                d::source(
                    error.explanation.as_mut().unwrap(),
                    Path::new(source.name()),
                    Some(source.span(0..0).unwrap()),
                );
                error
            };
            let metadata = fs::symlink_metadata(source.name()).map_err(checked)?;
            let opened =
                open_regular(Path::new(source.name()), &metadata).map_err(|error| match error {
                    InputFailure::Io(error) => checked(error),
                    InputFailure::Changed | InputFailure::NotRegular => conflict(
                        path,
                        Path::new(source.name()),
                        "recheck package source",
                        "A package source no longer identifies the original regular file.",
                        None,
                    ),
                })?;
            opened
                .take(MAX_PACKAGE_BYTES as u64 + 1)
                .read_to_end(&mut observed)
                .map_err(checked)?;
            if observed != source.text().as_bytes() {
                return Err(conflict(
                    path,
                    Path::new(source.name()),
                    "recheck package source",
                    "A package source changed after this lock was constructed.",
                    None,
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn publication_errors_distinguish_before_and_after_rename() {
        for (stage, published) in [
            ("write pending lock", false),
            ("publish lock", false),
            ("synchronize lock directory", true),
        ] {
            let error = publication(
                Path::new("rava.lock"),
                stage,
                std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            );
            let evidence = error.explanation.unwrap();
            assert_eq!(evidence.validate(), Ok(()));
            assert!(evidence.facts.iter().any(|f|matches!(&f.value, FactValue::Publication {published: observed,..} if *observed == published)));
            assert_eq!(error.message.contains("was published"), published);
        }
    }
}
