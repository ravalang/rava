//! The permission description of a checked program's entry: what `rava inspect` prints for
//! source, and what `rava build` embeds in the executable for a launch to read.
use rava_core::{VerifiedProgram, entry::Input};
use rava_host::policy::Description;
use rava_source::Diagnostic;

pub fn permission_description(program: &VerifiedProgram) -> Result<Description, Diagnostic> {
    let entry = program.selected_entry()?;
    let function = &program.functions()[entry.function.0];
    let grants: Vec<(String, String)> = entry
        .parameters
        .iter()
        .filter_map(|p| match &p.source {
            Input::Grant(kind) => Some((p.label.clone(), kind.clone())),
            Input::Arguments => None,
        })
        .collect();
    let arguments = entry
        .parameters
        .iter()
        .any(|p| p.source == Input::Arguments);
    Ok(Description::new(
        program.profile().language(),
        &function.name,
        arguments,
        &grants,
        |_| None,
    ))
}
