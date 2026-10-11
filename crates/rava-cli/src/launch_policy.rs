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
