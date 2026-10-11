//! The runner's authority on the command line: a launch policy (`--grants FILE`) and short
//! flags (`--read LABEL=PATH`, `--write LABEL=PATH`), beside the legacy `--manifest` and
//! `--grant` selections. `rava run` forwards the options to the program it builds, whose
//! runtime evaluates them with the same evaluator `rava reference` uses here.
use rava_host::{
    HostError, LaunchSelections,
    policy::{self, DocumentInput, Flag, FlagKind, Inputs},
};
use rava_source::Diagnostic;
use std::{ffi::OsString, path::PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub grants: Option<PathBuf>,
    pub flags: Vec<(FlagKind, String)>,
}

impl LaunchOptions {
    pub fn is_empty(&self) -> bool {
        self.grants.is_none() && self.flags.is_empty()
    }

    /// The options as a built program receives them.
    pub fn arguments(&self) -> Vec<OsString> {
        let mut arguments = Vec::new();
        if let Some(path) = &self.grants {
            arguments.push("--grants".into());
            arguments.push(path.clone().into_os_string());
        }
        for (kind, value) in &self.flags {
            arguments.push(kind.option().into());
            arguments.push(value.into());
        }
        arguments
    }

    /// Reads the policy document and the flags. Relative flag paths resolve against the
    /// working directory; relative roots in the document against the document's folder.
    pub fn inputs(&self) -> Result<Inputs, HostError> {
        let document = match &self.grants {
            Some(path) => Some(DocumentInput {
                name: path.display().to_string(),
                text: rava_host::read_manifest(path)?,
                base: Some(
                    path.parent()
                        .filter(|parent| !parent.as_os_str().is_empty())
                        .map_or_else(|| PathBuf::from("."), PathBuf::from),
                ),
            }),
            None => None,
        };
        let flags = self
            .flags
            .iter()
            .map(|(kind, value)| Flag::parse(*kind, value))
            .collect::<Result<Vec<_>, _>>()?;
        let working_directory = std::env::current_dir()
            .map_err(|error| HostError::io("read the working directory", None, &error))?;
        Ok(Inputs {
            document,
            flags,
            working_directory,
        })
    }

    pub fn evaluate(
        &self,
        parameters: &[(String, String)],
    ) -> Result<policy::Evaluated, HostError> {
        policy::evaluate(&self.inputs()?, parameters)
    }
}

/// The authority a launch passes on: the arguments a built program receives, and the
/// selections the reference engine installs.
#[derive(Debug, Default)]
pub struct Launch {
    pub forward: Vec<OsString>,
    pub selections: LaunchSelections,
}

/// The entry's grant parameters as `(label, source type)`, in order.
pub fn entry_grants(
    program: &rava_core::VerifiedProgram,
) -> Result<Vec<(String, String)>, Diagnostic> {
    Ok(program
        .selected_entry()?
        .parameters
        .iter()
        .filter_map(|p| match &p.source {
            rava_core::entry::Input::Grant(kind) => Some((p.label.clone(), kind.clone())),
            _ => None,
        })
        .collect())
}

/// What `rava inspect` and `rava plan` describe: a source file, a package, or a built
/// executable read without running it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    File(PathBuf),
    Manifest(PathBuf),
    Executable(PathBuf),
}

fn print(text: &str) -> u8 {
    if crate::write_stdout(text).is_ok() {
        0
    } else {
        74
    }
}

/// Prints a description as text, or as its embedded JSON.
pub fn print_description(description: &policy::Description, json: bool) -> u8 {
    if json {
        print(&format!("{}\n", description.encode()))
    } else {
        print(&description.render())
    }
}

/// Plans a launch against a description and prints the plan; 1 when a requirement is not met.
pub fn print_plan(description: &policy::Description, launch: &LaunchOptions, json: bool) -> u8 {
    match launch.evaluate(&description.parameters()) {
        Ok(evaluated) => {
            if json {
                let value = serde_json::json!({"success": true, "plan": evaluated.plan});
                print(&format!("{value}\n"))
            } else {
                print(&evaluated.plan.render())
            }
        }
        Err(error) => {
            crate::report(None, &[error.diagnostic("E_GRANT")], json);
            1
        }
    }
}

/// Reads a built program's description, plans the launch and, when every requirement is
/// met, starts the program with the resolved policy on its policy descriptor.
#[cfg(unix)]
pub fn launch(
    program: &std::path::Path,
    launch: &LaunchOptions,
    input: &[OsString],
    json: bool,
) -> u8 {
    let evaluated = match policy::read_description(program)
        .and_then(|description| launch.evaluate(&description.parameters()))
    {
        Ok(evaluated) => evaluated,
        Err(error) => {
            crate::report(None, &[error.diagnostic("E_GRANT")], json);
            return 1;
        }
    };
    let mut arguments = Vec::new();
    if !input.is_empty() {
        arguments.push(OsString::from("--"));
        arguments.extend(input.iter().cloned());
    }
    match policy::launch(program, evaluated.document.as_bytes(), &arguments) {
        Ok(status) => {
            use std::os::unix::process::ExitStatusExt;
            if let Some(signal) = status.signal() {
                return u8::try_from(128 + signal).unwrap_or(1);
            }
            status
                .code()
                .and_then(|c| u8::try_from(c).ok())
                .unwrap_or(1)
        }
        Err(error) => {
            crate::report(None, &[crate::failures::launch(program, &error)], json);
            1
        }
    }
}
