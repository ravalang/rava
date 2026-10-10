//! Checked workspace references and rename over retained immutable snapshots.
mod index;
use crate::{
    failure::WorkspaceError,
    workspace::{
        Analysis, Location, Position, ToolingWorkspace, byte_offset, location, path_from_uri,
    },
};
pub(crate) use index::WrittenNames;
use index::{Definition, Index, Occurrence};
use rava_compiler::package::{ModuleOrigin, hash};
use rava_source::{SourceSnapshot, diagnostic::Reason};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

fn unavailable(uri: &str, detail: &str) -> WorkspaceError {
    WorkspaceError::requirement(
        Reason::WorkspaceState,
        uri,
        "rename this declaration",
        detail,
    )
}
fn checked(analysis: &Analysis, uri: &str) -> Result<(), WorkspaceError> {
    if analysis.successful {
        Ok(())
    } else {
        Err(unavailable(
            uri,
            "Resolve the current workspace diagnostics before renaming a declaration.",
        ))
    }
}
/// Known checked references, ordered by URI and original UTF-16 range.
pub fn references(
    analysis: &Analysis,
    uri: &str,
    position: Position,
    include_declaration: bool,
) -> Result<Value, WorkspaceError> {
    if !analysis.successful {
        return Ok(json!([]));
    }
    let index = Index::new(analysis)?;
    let Some(selected) = index.selected(analysis, uri, position) else {
        return Ok(json!([]));
    };
    let mut locations = index
        .occurrences
        .iter()
        .filter(|o| o.same_identity(selected, analysis) && (include_declaration || !o.declaration))
        .map(|o| o.at.clone())
        .collect::<Vec<_>>();
    locations.sort_by(|a, b| (&a.uri, a.start, a.end).cmp(&(&b.uri, b.start, b.end)));
    locations.dedup();
    Ok(json!(
        locations.iter().map(Location::json).collect::<Vec<_>>()
    ))
}
fn current(
    workspace: &ToolingWorkspace,
    analysis: &Analysis,
    uri: &str,
) -> Result<(), WorkspaceError> {
    for (name, expected) in &analysis.source_hashes {
        let source = workspace.source(name)?;
        if hash(source.text().as_bytes()) != *expected {
            return Err(unavailable(
                uri,
                "The workspace changed after this analysis. Request rename again on the current source.",
            ));
        }
    }
    Ok(())
}
fn editable(
    workspace: &ToolingWorkspace,
    analysis: &Analysis,
    request: &str,
    selected: &Occurrence,
    at: &Location,
) -> Result<(), WorkspaceError> {
    workspace.check_edit_authority(analysis, &at.uri)?;
    let path = path_from_uri(&at.uri)?;
    if analysis
        .source_role(&at.uri)
        .is_some_and(|role| role != rava_compiler::package::local::SourceRole::Application)
    {
        return Err(unavailable(
            &at.uri,
            "Rename edits require this selected project's Application source.",
        ));
    }
    match analysis.origins.get(&at.uri) {
        Some(ModuleOrigin::Standard { .. }) => {
            return Err(unavailable(
                &at.uri,
                "Standard library declarations are read-only.",
            ));
        }
        Some(ModuleOrigin::Resolved) => {
            if analysis.source_role(&at.uri)
                != Some(rava_compiler::package::local::SourceRole::Application)
            {
                return Err(unavailable(
                    &at.uri,
                    "Rename edits require this selected project's Application source.",
                ));
            }
        }
        Some(ModuleOrigin::Project { project_root, .. }) => {
            if let Some(manifest) = workspace.manifest_for(request) {
                let request_root = manifest.parent().and_then(|p| p.canonicalize().ok());
                if request_root.as_deref() != Some(project_root.as_path())
                    || !path.starts_with(project_root)
                {
                    return Err(unavailable(
                        &at.uri,
                        "Rename edits must belong to this project's checked modules.",
                    ));
                }
            } else {
                let source = analysis.sources.get(request).ok_or_else(|| {
                    unavailable(
                        request,
                        "The request source must be present in this analysis.",
                    )
                })?;
                if source.name() != path.to_string_lossy() {
                    return Err(unavailable(
                        &at.uri,
                        "Rename edits must belong to the checked standalone source.",
                    ));
                }
            }
        }
        None => {
            if at.uri != request || at.uri != selected.definition.uri {
                return Err(unavailable(
                    &at.uri,
                    "Rename edits must belong to the checked standalone source.",
                ));
            }
        }
    }
    if std::fs::metadata(&path).is_ok_and(|m| m.permissions().readonly()) {
        return Err(unavailable(&at.uri, "This source is read-only."));
    }
    Ok(())
}
fn prepared<'a>(
    workspace: &ToolingWorkspace,
    analysis: &Analysis,
    index: &'a Index,
    uri: &str,
    position: Position,
) -> Result<Option<&'a Occurrence>, WorkspaceError> {
    checked(analysis, uri)?;
    current(workspace, analysis, uri)?;
    let Some(selected) = index.selected(analysis, uri, position) else {
        return Ok(None);
    };
    if matches!(selected.definition.namespace, "label" | "vocabulary") || selected.name == "it" {
        return Err(unavailable(
            uri,
            "Rename is unavailable for this source construct's current occurrence coverage.",
        ));
    }
    index.coverage(analysis, selected)?;
    for occurrence in index
        .occurrences
        .iter()
        .filter(|o| o.definition == selected.definition)
    {
        editable(workspace, analysis, uri, selected, &occurrence.at)?;
    }
    if let Some(key) = &selected.canonical
        && matches!(
            key.module,
            rava_source::identity::ModuleIdentity::Standard { .. }
                | rava_source::identity::ModuleIdentity::Core { .. }
        )
    {
        return Err(unavailable(
            uri,
            "This declaration belongs to a read-only library.",
        ));
    }
    Ok(Some(selected))
}
/// Validate the current declaration and expose the exact written-name range.
pub fn prepare_rename(
    workspace: &ToolingWorkspace,
    analysis: &Analysis,
    uri: &str,
    position: Position,
) -> Result<Value, WorkspaceError> {
    let index = Index::new(analysis)?;
    Ok(
        match prepared(workspace, analysis, &index, uri, position)? {
            Some(selected) => json!({"range":selected.at.range(),"placeholder":selected.name}),
            None => Value::Null,
        },
    )
}
#[derive(Clone, Debug)]
struct Edit {
    at: Location,
    text: String,
}
fn replacement(selected: &Occurrence, name: &str) -> Result<String, WorkspaceError> {
    let name = name
        .strip_prefix('`')
        .and_then(|n| n.strip_suffix('`'))
        .unwrap_or(name);
    if name.is_empty() || name.len() > rava_syntax::MAX_RECORD_NAME {
        return Err(unavailable(
            &selected.at.uri,
            "Use a nonempty Rava name within the supported name length.",
        ));
    }
    let words = name.split(' ').collect::<Vec<_>>();
    if words.iter().any(|word| {
        word.is_empty()
            || !word
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
            || !word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    }) || words.len() > 1 && !selected.function
    {
        return Err(unavailable(
            &selected.at.uri,
            "Use a valid Rava name. Only function names can contain several words.",
        ));
    }
    Ok(name.into())
}
fn translate(offset: usize, edits: &[Edit], end: bool) -> usize {
    let mut delta = 0isize;
    for edit in edits {
        let at = &edit.at.bytes;
        // Source ranges are half-open: an edit starting at their end belongs
        // to the next construct, so this boundary stays before that edit.
        if offset <= at.start {
            break;
        }
        if offset < at.end {
            return at.start.saturating_add_signed(delta) + if end { edit.text.len() } else { 0 };
        }
        delta += edit.text.len() as isize - at.len() as isize;
    }
    offset.saturating_add_signed(delta)
}
fn mapped_definition(definition: &Definition, edits: &BTreeMap<String, Vec<Edit>>) -> Definition {
    let local = edits.get(&definition.uri).map_or(&[][..], Vec::as_slice);
    Definition {
        namespace: definition.namespace,
        uri: definition.uri.clone(),
        start: translate(definition.start, local, false),
        end: translate(definition.end, local, true),
    }
}
fn proof(
    index: &Index,
    edits: &BTreeMap<String, Vec<Edit>>,
) -> BTreeSet<(String, usize, usize, Definition)> {
    index
        .occurrences
        .iter()
        .map(|o| {
            let local = edits.get(&o.at.uri).map_or(&[][..], Vec::as_slice);
            (
                o.at.uri.clone(),
                translate(o.at.bytes.start, local, false),
                translate(o.at.bytes.end, local, true),
                mapped_definition(&o.definition, edits),
            )
        })
        .collect()
}
/// Prepare source edits, checking the proposed whole-workspace binding graph.
/// The caller applies the returned documentChanges; this function writes no file.
pub fn rename(
    workspace: &mut ToolingWorkspace,
    analysis: &Analysis,
    uri: &str,
    position: Position,
    new_name: &str,
) -> Result<Value, WorkspaceError> {
    let index = Index::new(analysis)?;
    let selected = prepared(workspace, analysis, &index, uri, position)?.ok_or_else(|| {
        unavailable(
            uri,
            "Select a checked declaration name or one of its references.",
        )
    })?;
    let name = replacement(selected, new_name)?;
    let mut edits = BTreeMap::<String, Vec<Edit>>::new();
    for occurrence in index
        .occurrences
        .iter()
        .filter(|o| o.definition == selected.definition)
    {
        // Quotes belong to source syntax and stay outside the edited contents.
        edits
            .entry(occurrence.at.uri.clone())
            .or_default()
            .push(Edit {
                at: occurrence.at.clone(),
                text: name.clone(),
            });
    }
    for values in edits.values_mut() {
        values.sort_by_key(|e| (e.at.bytes.start, e.at.bytes.end));
        values.dedup_by(|a, b| a.at == b.at);
        if values
            .windows(2)
            .any(|p| p[0].at.bytes.end > p[1].at.bytes.start)
        {
            return Err(unavailable(
                uri,
                "Rename requires distinct, non-overlapping source name ranges.",
            ));
        }
    }
    let mut candidate = workspace.refactoring_copy();
    for (at, values) in &edits {
        let mut text = analysis.sources[at].text().to_owned();
        for edit in values.iter().rev() {
            text.replace_range(edit.at.bytes.clone(), &edit.text);
        }
        if let Some(document) = candidate.documents().get(at) {
            let version = document.version.checked_add(1).ok_or_else(|| {
                unavailable(at, "The document version has reached its supported limit.")
            })?;
            candidate.change(at, version, &text)?;
        } else {
            candidate.open(at, 0, &text)?;
        }
    }
    let proposed = candidate.analyze(uri)?;
    if !proposed.successful {
        return Err(unavailable(
            uri,
            "The proposed name changes the checked meaning of this workspace or conflicts with another declaration. Choose another name.",
        ));
    }
    if analysis.configuration != proposed.configuration
        || analysis
            .source_hashes
            .keys()
            .ne(proposed.source_hashes.keys())
    {
        return Err(unavailable(
            uri,
            "The package configuration or source graph changed during rename. Request rename again.",
        ));
    }
    let new_index = Index::new(&proposed)?;
    if proof(&index, &edits) != proof(&new_index, &BTreeMap::new()) {
        return Err(unavailable(
            uri,
            "The proposed name would change another reference's declaration or leave an occurrence unresolved. Choose another name.",
        ));
    }
    current(workspace, analysis, uri)?;
    // Re-load configuration as well as source snapshots before publishing edits.
    let fresh = workspace.analyze(uri)?;
    if !fresh.successful
        || fresh.configuration != analysis.configuration
        || fresh.source_hashes != analysis.source_hashes
    {
        return Err(unavailable(
            uri,
            "The workspace changed while rename was checked. Request rename again.",
        ));
    }
    Ok(
        json!({"documentChanges":edits.into_iter().map(|(uri,values)|json!({"textDocument":{"uri":uri,"version":workspace.documents().get(&uri).map(|d|d.version)},"edits":values.into_iter().map(|e|json!({"range":e.at.range(),"newText":e.text})).collect::<Vec<_>>() })).collect::<Vec<_>>()}),
    )
}
