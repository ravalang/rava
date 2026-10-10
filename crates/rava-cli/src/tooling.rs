//! Shared immutable input preparation for documentation and tests.
use super::*;
use rava_compiler::{
    metadata::{self, View},
    package::{Package, PackageError},
};
use rava_tooling::metadata::examples::PackageExamples;
use tooling_command::{Action, Options, Selector};

struct Loaded {
    package: Package,
    session: Option<rava_compiler::package::HostSession>,
}
fn load(
    options: &Options,
    context: &rava_compiler::standard::StandardContext,
    retained_context: usize,
) -> Result<Loaded, PackageError> {
    let retained = options.metadata_bytes() + retained_context;
    let session = options
        .toolchain
        .as_ref()
        .map(|path| {
            rava_compiler::package::HostSession::open(path, retained).map_err(|error| {
                PackageError {
                    sources: vec![],
                    diagnostics: vec![error],
                }
            })
        })
        .transpose()?;
    let package = match &options.selector {
        Selector::Manifest(path) => {
            if let Some(session) = &session {
                session.load_package(path, options.configuration.as_deref(), context, retained)?
            } else {
                Package::load_with_context(path, context)?
            }
        }
        Selector::File(path) => {
            let name = path.to_string_lossy();
            let file = File::open(path).map_err(|e| PackageError {
                sources: vec![],
                diagnostics: vec![SourceError::Io(e).diagnostic(&name)],
            })?;
            let source = SourceStore::default()
                .add_reader(name.as_ref(), file, SourceLimit::default())
                .map_err(|e| PackageError {
                    sources: vec![],
                    diagnostics: vec![e.diagnostic(&name)],
                })?;
            Package::standalone_with_context(source, context)?
        }
    };
    if session.is_none() && matches!(options.selector, Selector::Manifest(_)) {
        let errors = |diagnostics| PackageError {
            sources: package.sources(),
            diagnostics,
        };
        let checked = package.compile(None).map_err(errors)?;
        let data = package.lock_data(&checked).map_err(|e| errors(vec![e]))?;
        package
            .check_lock(&data, options.locked)
            .map_err(|e| errors(vec![e]))?;
    }
    Ok(Loaded { package, session })
}

pub(super) fn test_error(
    reason: rava_source::diagnostic::Reason,
    message: &str,
    span: Option<rava_source::Span>,
) -> Diagnostic {
    use rava_source::diagnostic::{Explanation, FactValue};
    let mut explanation = Explanation::new(reason);
    explanation.fact(
        FactValue::Requirement {
            rule: "R068".into(),
            detail: message.into(),
        },
        span,
    );
    match span {
        Some(span) => Diagnostic::at("E_TEST", "R068", message, span),
        None => Diagnostic::error("E_TEST", message),
    }
    .explained(explanation)
}
fn require_launch(
    options: &Options,
    launch: Option<&rava_host::test_process::launch::LaunchContext>,
) -> Result<(), Diagnostic> {
    if options.action == Action::Test
        && options.toolchain.is_some()
        && !options.list
        && launch.is_none()
    {
        Err(test_error(
            rava_source::diagnostic::Reason::TestEntry,
            "Configured tests need a caller-owned launch context. Use execute_with_launch_context with an explicit environment and working directory.",
            None,
        ))
    } else {
        Ok(())
    }
}
pub(super) fn execute(
    options: Options,
    context: &rava_compiler::standard::StandardContext,
    launch: Option<&rava_host::test_process::launch::LaunchContext>,
) -> u8 {
    if let Err(error) = require_launch(&options, launch) {
        return failed(&options, &[], &[error]);
    }
    let retained_context = launch.map_or(0, |launch| launch.metadata_bytes());
    let loaded = match load(&options, context, retained_context) {
        Ok(loaded) => loaded,
        Err(error) => return failed(&options, &error.sources, &error.diagnostics),
    };
    let package = &loaded.package;
    if options.action == Action::Metadata {
        return explain_metadata(&options, package);
    }
    let view = if options.action == Action::Doc {
        View::Public
    } else {
        View::Local
    };
    let admitted = if loaded.session.is_some() {
        match metadata::checked_package_with_retained(package, view, 0) {
            Ok(checked) => Some(checked),
            Err(errors) => return failed(&options, &package.sources(), &errors),
        }
    } else {
        None
    };
    let ordinary = if admitted.is_none() {
        match metadata::checked_package(package, view) {
            Ok(checked) => Some(checked),
            Err(errors) => return failed(&options, &package.sources(), &errors),
        }
    } else {
        None
    };
    let checked = admitted
        .as_ref()
        .map(|value| value.checked())
        .or(ordinary.as_ref())
        .expect("one checked metadata owner");
    if options.action == Action::Doc {
        let result = if let Some(admitted) = &admitted {
            rava_tooling::metadata::export::assemble_with_retained(
                checked,
                View::Public,
                package.metadata_bytes() + admitted.metadata_bytes(),
            )
            .and_then(|export| {
                let mut examples = ConfiguredExamples {
                    package,
                    extra: admitted.metadata_bytes() + export.metadata_bytes(),
                };
                documentation::execute_export(checked, export.export(), &mut examples, options.json)
            })
        } else {
            documentation::execute(checked, &mut PackageExamples::new(package), options.json)
        };
        return match result {
            Ok(bytes) => {
                if io::stdout().lock().write_all(&bytes).is_ok() {
                    0
                } else {
                    74
                }
            }
            Err(errors) => failed(&options, &package.sources(), &errors),
        };
    }
    testing::execute(
        options,
        package,
        checked,
        loaded.session.as_ref(),
        launch,
        admitted.as_ref().map_or(0, |value| value.metadata_bytes()),
    )
}

pub(super) struct ConfiguredExamples<'a> {
    pub package: &'a Package,
    /// Other admitted metadata beside the Package; source bodies keep their
    /// existing export/source arenas through the checked example call.
    pub extra: usize,
}
impl rava_tooling::metadata::export::ExampleChecker for ConfiguredExamples<'_> {
    fn check(
        &mut self,
        input: &rava_tooling::metadata::export::ExampleInput,
    ) -> Result<(), Vec<Diagnostic>> {
        use rava_tooling::metadata::parser::ExampleMode;
        if input.example.mode == ExampleMode::Illustrative {
            return Ok(());
        }
        let prepared = self
            .package
            .prepare_example_with_retained(input.generated.clone(), self.extra)?;
        let checked = prepared.check_with_retained(self.extra)?;
        if input.example.mode == ExampleMode::Check {
            return Ok(());
        }
        match checked.test() {
            Ok(test) if test.parameters.is_empty() && test.effects.is_empty() => Ok(()),
            Err(error) => Err(vec![error.clone()]),
            _ => Err(vec![test_error(
                rava_source::diagnostic::Reason::TestEntry,
                "A test example needs one pure, monomorphic, zero-parameter main returning an accepted assertion.",
                input.generated.span(0..0).ok(),
            )]),
        }
    }
}

fn explain_metadata(options: &Options, package: &Package) -> u8 {
    let configured = if package.configuration().is_some() {
        match package.compile_configured_with_retained(None, 0) {
            Ok(program) => Some(program),
            Err(errors) => return failed(options, &package.sources(), &errors),
        }
    } else {
        None
    };
    let ordinary = if configured.is_none() {
        match package.compile(None) {
            Ok(program) => Some(program),
            Err(errors) => return failed(options, &package.sources(), &errors),
        }
    } else {
        None
    };
    let program = configured
        .as_ref()
        .map(|value| value.program())
        .or(ordinary.as_ref())
        .expect("one checked program");
    let mut response = explanation::json_response(program, &package.manifest_source);
    if let Some(configuration) = package.configuration() {
        response["configuration_digest"] = configuration.digest().as_str().into();
        response["configuration"] = json!(configuration.record().root_configuration);
    }
    let metadata = if let Some(program) = &configured {
        metadata::checked_package_with_retained(
            package,
            View::Local,
            program.additional_metadata_bytes(),
        )
        .and_then(|checked| {
            rava_tooling::metadata::export::assemble_with_retained(
                checked.checked(),
                View::Local,
                package.metadata_bytes()
                    + program.additional_metadata_bytes()
                    + checked.metadata_bytes(),
            )
            .map(|export| export.into_parts().0)
        })
    } else {
        metadata::checked_package(package, View::Local)
            .and_then(|checked| rava_tooling::metadata::export::assemble(&checked, View::Local))
    };
    let status = match metadata {
        Ok(export) => {
            response["tooling_metadata"] = export.document().clone();
            response["diagnostics"] = json!([]);
            0
        }
        Err(errors) => {
            let sources = package.sources();
            let sources = Sources::new(sources.iter().map(std::sync::Arc::as_ref));
            response["tooling_metadata"] = serde_json::Value::Null;
            response["diagnostics"] = errors
                .iter()
                .map(|error| rava_diagnostics::diagnostic_json(&sources, error))
                .collect::<Vec<_>>()
                .into();
            1
        }
    };
    if write_stdout(&format!("{response}\n")).is_ok() {
        status
    } else {
        74
    }
}
pub(super) fn failed(
    options: &Options,
    sources: &[std::sync::Arc<SourceSnapshot>],
    errors: &[Diagnostic],
) -> u8 {
    if options.action == Action::Metadata {
        let sources = Sources::new(sources.iter().map(std::sync::Arc::as_ref));
        let diagnostics = errors
            .iter()
            .map(|e| rava_diagnostics::diagnostic_json(&sources, e))
            .collect::<Vec<_>>();
        let response = json!({"success":false,"profile":"M06-04-tasks","tooling_metadata":null,"diagnostics":diagnostics});
        if write_stdout(&format!("{response}\n")).is_err() {
            return 74;
        }
    } else if options.action == Action::Test && options.json {
        return testing::failed_json(options, sources, errors);
    } else {
        package::report_sources(sources, errors, options.json);
    }
    1
}

#[cfg(test)]
mod launch_tests {
    use super::*;
    #[test]
    fn configured_library_test_refuses_before_opening_inputs_without_launch_context() {
        let options = tooling_command::parse(
            &[
                "test",
                "--manifest",
                "/absent-project/rava.toml",
                "--toolchain",
                "/absent-selection.json",
            ]
            .map(OsString::from),
        )
        .unwrap();
        let error = require_launch(&options, None).unwrap_err();
        assert_eq!(error.code, "E_TEST");
        assert_eq!(
            error.explanation.as_ref().unwrap().reason,
            rava_source::diagnostic::Reason::TestEntry
        );
        assert!(error.message.contains("execute_with_launch_context"));
        let context = rava_host::test_process::launch::LaunchContext::from_values(
            &[],
            &std::env::temp_dir(),
            rava_host::test_capsule::MAX_RESOLVED_METADATA,
        )
        .unwrap();
        require_launch(&options, Some(&context)).unwrap();
    }
}
