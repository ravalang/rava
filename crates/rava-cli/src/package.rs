//! Package command dispatch shares the standalone native and reference engines.
use super::*;
use rava_compiler::package::Package;
pub(super) fn report_sources(
    sources: &[std::sync::Arc<SourceSnapshot>],
    errors: &[Diagnostic],
    json_output: bool,
) {
    report_all(
        &Sources::new(sources.iter().map(|s| s.as_ref())),
        errors,
        json_output,
    );
}

pub(super) fn execute(
    command: Command,
    context: &rava_compiler::standard::StandardContext,
    input: &[OsString],
    input_metadata: usize,
) -> u8 {
    let Command::Package {
        action,
        manifest,
        entry,
        grants,
        launch: options,
        locked,
        toolchain,
        configuration,
        migrate,
        output,
        json: json_output,
        syntax_only,
        format_check,
        native_policy,
        native_output_root,
    } = command
    else {
        unreachable!()
    };
    // Design 111: a graph with native code uses admitted adapters selected by
    // the host policy that --native-policy names.
    let native_host = match native_policy
        .as_deref()
        .map(super::native::NativeHost::open)
    {
        None => None,
        Some(Ok(host)) => Some(host),
        Some(Err(detail)) => {
            report(
                None,
                &[rava_compiler::package::native::native_error(
                    detail,
                    rava_source::native::NativeReason::NotAuthorized,
                )],
                json_output,
            );
            return 1;
        }
    };
    let retained = action.capacity()
        + selection_metadata(
            &manifest,
            toolchain.as_ref(),
            configuration.as_ref(),
            entry.as_ref(),
            &grants,
            output.as_ref(),
            input_metadata,
        );
    let session = match toolchain
        .as_deref()
        .map(|path| rava_compiler::package::HostSession::open(path, retained))
        .transpose()
    {
        Ok(session) => session,
        Err(error) => {
            report(None, &[error], json_output);
            return 1;
        }
    };
    let package = match if let Some(session) = &session {
        match (&native_host, action == "lock") {
            (Some(host), true) => session.update_native_lock(
                &manifest,
                configuration.as_deref(),
                context,
                migrate,
                retained,
                host.composition(),
                &mut |package| super::native::locked_rows(host, package),
            ),
            (Some(host), false) => session.load_native_package(
                &manifest,
                configuration.as_deref(),
                context,
                retained,
                host.composition(),
            ),
            (None, true) => session.update_lock(
                &manifest,
                configuration.as_deref(),
                context,
                migrate,
                retained,
            ),
            (None, false) => {
                session.load_package(&manifest, configuration.as_deref(), context, retained)
            }
        }
    } else {
        Package::load_with_context(&manifest, context)
    } {
        Ok(p) => p,
        Err(e) => {
            report_sources(&e.sources, &e.diagnostics, json_output);
            return 1;
        }
    };
    if action == "lock" && session.is_some() {
        if json_output {
            let selected = package.configuration().expect("configured package");
            let response = json!({"success":true,"lock":package.root.join("rava.lock"),
                "version":3,"configuration_digest":selected.digest().as_str(),
                "configuration":selected.record().root_configuration,
                "native":package.locked_native().map_or(0, |(_, native)| native.selections.len())});
            if write_stdout(&format!("{response}\n")).is_err() {
                return 74;
            }
        }
        return 0;
    }
    if action == "format" {
        return formatting::execute_package(&package, format_check, json_output);
    }
    if syntax_only {
        if !package.syntax_diagnostics().is_empty() {
            report_sources(
                &package.sources(),
                package.syntax_diagnostics(),
                json_output,
            );
            return 1;
        }
        if json_output && write_stdout(&format!(
                "{}\n",
                json!({"success":true,"syntax_only":true,"modules":package.modules.len(),"diagnostics":[]})
            )).is_err() { return 74; }
        return 0;
    }
    let configured = if session.is_some() {
        match package.compile_configured_with_retained(entry.as_deref(), 0) {
            Ok(program) => Some(program),
            Err(errors) => {
                report_sources(&package.sources(), &errors, json_output);
                return 1;
            }
        }
    } else {
        None
    };
    // Admitted adapters: check the lock against the current policy; to run
    // or build, bind the program to the admitted composition's products.
    let native_failure = |detail: String| {
        rava_compiler::package::native::native_error(
            detail,
            rava_source::native::NativeReason::NotAuthorized,
        )
    };
    let mut products = None;
    let configured = match (&native_host, configured) {
        (Some(host), Some(program)) if ["check", "inspect", "plan"].contains(&action.as_str()) => {
            if let Err(detail) = super::native::check_admitted(host, &package) {
                report(None, &[native_failure(detail)], json_output);
                return 1;
            }
            Some(program)
        }
        (Some(host), Some(program)) if ["build", "run", "reference"].contains(&action.as_str()) => {
            let admitted = match super::native::admitted_products(
                host,
                &package,
                native_output_root.as_deref(),
            ) {
                Ok(admitted) => admitted,
                Err(detail) => {
                    report(None, &[native_failure(detail)], json_output);
                    return 1;
                }
            };
            let bound = match super::native::bind_configured(&package, program, &admitted.set) {
                Ok(bound) => bound,
                Err(detail) => {
                    report(None, &[native_failure(detail)], json_output);
                    return 1;
                }
            };
            if action == "reference"
                && let Err(detail) = super::native::register_runner(&admitted)
            {
                report(None, &[native_failure(detail)], json_output);
                return 1;
            }
            products = Some(admitted);
            Some(bound)
        }
        (_, configured) => configured,
    };
    let ordinary = if configured.is_none() {
        match package.compile(entry.as_deref()) {
            Ok(program) => Some(program),
            Err(errors) => {
                report_sources(&package.sources(), &errors, json_output);
                return 1;
            }
        }
    } else {
        None
    };
    let compiled = match (&configured, &session) {
        (Some(program), Some(session)) => Compiled::Configured {
            program,
            locations: session.native_locations(),
            retained: package
                .metadata_bytes()
                .saturating_add(program.additional_metadata_bytes()),
            runtime: products.as_ref().map(|products| &products.archive),
        },
        _ => Compiled::Ordinary(ordinary.as_ref().expect("ordinary program")),
    };
    let program = compiled.program();
    if session.is_none() {
        let data = match package.lock_data(program) {
            Ok(d) => d,
            Err(e) => {
                report_sources(&package.sources(), &[e], json_output);
                return 1;
            }
        };
        let result = if action == "lock" {
            package.write_lock(&data)
        } else {
            package.check_lock(&data, locked)
        };
        if let Err(e) = result {
            report_sources(&package.sources(), &[e], json_output);
            return 1;
        }
        if action == "lock" {
            if json_output
                && write_stdout(&format!(
                    "{}\n",
                    json!({"success":true,"lock":package.root.join("rava.lock"),"data":data})
                ))
                .is_err()
            {
                return 74;
            }
            return 0;
        }
    }
    if ["run", "build", "reference", "inspect", "plan", "migrate"].contains(&action.as_str())
        && program.entry().is_none()
    {
        report(
            None,
            &[rava_source::diagnostic::entry::package_selection(
                &program
                    .functions()
                    .iter()
                    .filter(|f| !f.name.starts_with('$'))
                    .map(|f| f.name.clone())
                    .collect::<Vec<_>>(),
            )],
            json_output,
        );
        return 1;
    }
    if action == "migrate" {
        return migrate_grants(&package, program, &grants, json_output);
    }
    let launch = if ["run", "reference"].contains(&action.as_str()) {
        let selected = match program.selected_entry() {
            Ok(entry) => entry,
            Err(d) => {
                report_sources(&package.sources(), &[d], json_output);
                return 1;
            }
        };
        let params = selected
            .parameters
            .iter()
            .filter_map(|p| match &p.source {
                rava_core::entry::Input::Grant(kind) => Some((p.label.clone(), kind.clone())),
                _ => None,
            })
            .collect::<Vec<_>>();
        // A launch policy or flags replace the manifest's legacy grant selections.
        let selected = if options.is_empty() {
            rava_host::launch_selections(
                package.manifest_source.text(),
                &package.root,
                &grants,
                &params,
            )
            .map(|selections| {
                let mut forward: Vec<std::ffi::OsString> =
                    vec!["--manifest".into(), manifest.clone().into_os_string()];
                for mapping in &grants {
                    forward.push("--grant".into());
                    forward.push(mapping.into());
                }
                crate::launch_policy::Launch {
                    forward,
                    selections,
                }
            })
        } else {
            options
                .evaluate(&params)
                .map(|evaluated| crate::launch_policy::Launch {
                    forward: options.arguments(),
                    selections: evaluated.selections,
                })
        };
        match selected {
            Ok(launch) => Some(launch),
            Err(message) => {
                report(None, &[message.diagnostic("E_GRANT")], json_output);
                return 1;
            }
        }
    } else {
        if !grants.is_empty() {
            report(
                None,
                &[rava_host::HostError::requirement(rava_source::diagnostic::Reason::GrantRequest, "select grants", "Grant selection applies when running the program.", "Pass --grant with run or reference; building records capability requirements for the later launch.").diagnostic("E_GRANT")],
                json_output,
            );
            return 1;
        }
        None
    };
    let command = match action.as_str() {
        "check" => Command::Check {
            file: manifest,
            json: json_output,
        },
        "explain" => Command::Explain {
            file: manifest,
            json: json_output,
        },
        "run" => Command::Run {
            file: manifest,
            json: json_output,
            launch: Default::default(),
        },
        "reference" => Command::Reference {
            file: manifest,
            json: json_output,
            launch: Default::default(),
        },
        "build" => Command::Build {
            file: manifest,
            json: json_output,
            output: output.expect("validated build output"),
        },
        "inspect" => Command::Inspect {
            target: crate::launch_policy::Target::Manifest(manifest),
            json: json_output,
        },
        "plan" => Command::Plan {
            target: crate::launch_policy::Target::Manifest(manifest),
            launch: options,
            json: json_output,
        },
        _ => unreachable!(),
    };
    execute_compiled(
        command,
        &package.manifest_source,
        compiled,
        json_output,
        launch,
        input,
    )
}

#[allow(clippy::too_many_arguments)]
fn selection_metadata(
    manifest: &PathBuf,
    toolchain: Option<&PathBuf>,
    configuration: Option<&String>,
    entry: Option<&String>,
    grants: &Vec<String>,
    output: Option<&PathBuf>,
    input_metadata: usize,
) -> usize {
    std::mem::size_of::<Command>()
        + manifest.capacity()
        + toolchain.map_or(0, PathBuf::capacity)
        + configuration.map_or(0, String::capacity)
        + entry.map_or(0, String::capacity)
        + output.map_or(0, PathBuf::capacity)
        + grants.capacity() * std::mem::size_of::<String>()
        + grants.iter().map(String::capacity).sum::<usize>()
        + input_metadata
}

/// `rava migrate`: prints the launch policy equivalent to the manifest's legacy selections.
fn migrate_grants(
    package: &rava_compiler::package::Package,
    program: &rava_core::VerifiedProgram,
    grants: &[String],
    json_output: bool,
) -> u8 {
    let params = match crate::launch_policy::entry_grants(program) {
        Ok(params) => params,
        Err(diagnostic) => {
            report_sources(&package.sources(), &[diagnostic], json_output);
            return 1;
        }
    };
    let working_directory = match std::env::current_dir() {
        Ok(directory) => directory,
        Err(error) => {
            let failure = rava_host::HostError::io("read the working directory", None, &error);
            report(None, &[failure.diagnostic("E_GRANT")], json_output);
            return 1;
        }
    };
    match rava_host::policy::migrate(
        package.manifest_source.text(),
        &package.root,
        grants,
        &params,
        &working_directory,
    ) {
        Ok(migration) => {
            let text = if json_output {
                let value = serde_json::json!({
                    "success": true,
                    "policy": migration.policy,
                    "changes": migration.changes,
                });
                format!("{value}\n")
            } else {
                migration.policy
            };
            if crate::write_stdout(&text).is_ok() {
                0
            } else {
                74
            }
        }
        Err(error) => {
            report(None, &[error.diagnostic("E_GRANT")], json_output);
            1
        }
    }
}
