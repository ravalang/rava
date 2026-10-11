//! The permission description of a checked program's entry: what `rava inspect` prints for
//! source, and what `rava build` embeds in the executable for a launch to read. Purposes come
//! from the entry's documentation block, one `## @grant LABEL TEXT` line per grant argument.
use rava_core::{VerifiedProgram, entry::Input};
use rava_host::policy::Description;
use rava_source::{
    Diagnostic, SourceSnapshot, Span,
    diagnostic::{Explanation, FactValue, Reason},
};
use std::collections::BTreeMap;

/// The longest purpose text a `@grant` line may give.
pub const MAX_GRANT_PURPOSE_BYTES: usize = 1024;

/// Whether `label` has the shape of an entry argument label.
pub fn grant_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 64
        && label.as_bytes()[0].is_ascii_lowercase()
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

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
    let purposes = purposes(program, function.span, &grants)?;
    Ok(Description::new(
        program.profile().language(),
        &function.name,
        arguments,
        &grants,
        |label| purposes.get(label).cloned(),
    ))
}

/// Checks the entry's `@grant` lines, for `rava check`. A program without a runnable entry
/// has none to check.
pub fn check_grant_purposes(program: &VerifiedProgram) -> Result<(), Diagnostic> {
    if program.selected_entry().is_err() {
        return Ok(());
    }
    permission_description(program).map(|_| ())
}

fn refusal(source: &SourceSnapshot, at: Span, detail: &str) -> Diagnostic {
    let mut explanation = Explanation::new(Reason::MetadataDirective);
    explanation.fact(
        FactValue::Source {
            name: source.name().into(),
            byte_offset: Some(at.range().start),
            byte_length: Some(at.range().len()),
        },
        Some(at),
    );
    explanation.fact(
        FactValue::Requirement {
            rule: "R054".into(),
            detail: detail.into(),
        },
        Some(at),
    );
    Diagnostic::at("E_METADATA", "R054", detail, at).explained(explanation)
}

/// The purposes in the `## @rava 1` block directly above the entry, by label. Each label must
/// name one of the entry's grant arguments, once.
fn purposes(
    program: &VerifiedProgram,
    declaration: Span,
    grants: &[(String, String)],
) -> Result<BTreeMap<String, String>, Diagnostic> {
    let mut found = BTreeMap::new();
    let Some(source) = program
        .sources()
        .iter()
        .find(|source| source.slice(declaration).is_ok())
    else {
        return Ok(found);
    };
    let text = source.text();
    let mut cursor = text[..declaration.range().start]
        .rfind('\n')
        .map_or(0, |at| at + 1);
    // The comment lines directly above the declaration, nearest last.
    let mut lines = Vec::new();
    while cursor > 0 {
        let start = text[..cursor - 1].rfind('\n').map_or(0, |at| at + 1);
        let raw = text[start..cursor].trim_end_matches(['\n', '\r']);
        let Some(comment) = raw.strip_prefix("##") else {
            break;
        };
        lines.push((
            start,
            raw.len(),
            comment.strip_prefix(' ').unwrap_or(comment),
        ));
        cursor = start;
    }
    lines.reverse();
    let Some(marker) = lines.iter().position(|(_, _, body)| *body == "@rava 1") else {
        return Ok(found);
    };
    for (start, length, body) in &lines[marker + 1..] {
        let Some(value) = body.strip_prefix("@grant") else {
            continue;
        };
        if !value.is_empty() && !value.starts_with(char::is_whitespace) {
            continue;
        }
        let at = source
            .span(*start..*start + *length)
            .expect("a line of this source");
        let value = value.trim();
        let (label, purpose) = value
            .split_once(char::is_whitespace)
            .map_or((value, ""), |(label, purpose)| (label, purpose.trim()));
        if !grant_label(label) || purpose.is_empty() || purpose.len() > MAX_GRANT_PURPOSE_BYTES {
            return Err(refusal(
                source,
                at,
                "@grant needs an argument label and a purpose of at most 1,024 bytes.",
            ));
        }
        if !grants.iter().any(|(name, _)| name == label) {
            return Err(refusal(
                source,
                at,
                &format!("`@grant {label}` names no grant argument of this entry."),
            ));
        }
        if found.insert(label.to_owned(), purpose.to_owned()).is_some() {
            return Err(refusal(
                source,
                at,
                "Each grant label may have one @grant line.",
            ));
        }
    }
    Ok(found)
}
