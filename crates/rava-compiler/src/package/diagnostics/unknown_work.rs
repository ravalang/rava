//! Unknown-name assistance keeps original output on the caller's work cursor.
use super::*;
use crate::package::local::LinkedSymbols;
use rava_source::diagnostic::Fact;
use std::{cmp::Ordering, mem::size_of, slice};

type Rank<'a> = (usize, &'a String);
const ALTERNATIVES: usize = 256;
const HINTS: usize = 5;
const PREVIEW_NAMES: usize = 8;
type OutputWorkspace<'a> = (
    Explanation,
    FactValue,
    Proposal,
    SourceEdit,
    Label,
    Diagnostic,
    [String; 4],
    [Vec<String>; 4],
    Vec<Rank<'a>>,
    slice::Iter<'a, String>,
    slice::Iter<'a, Rank<'a>>,
    slice::Iter<'a, &'a str>,
    std::fmt::Arguments<'a>,
    [&'a str; 12],
    &'a [String],
    &'a [Rank<'a>],
    Span,
    [usize; 12],
    [&'a mut dyn FnMut(usize) -> Result<(), Diagnostic>; 3],
    Result<Option<usize>, Diagnostic>,
    [Result<Diagnostic, Diagnostic>; 2],
);
type SortWorkspace<'a> = (
    [&'a mut [Rank<'a>]; 4],
    [&'a Rank<'a>; 4],
    [&'a str; 4],
    [&'a [u8]; 4],
    [std::iter::Rev<std::ops::Range<usize>>; 2],
    std::ops::Range<usize>,
    [usize; 12],
    [Ordering; 3],
    [&'a mut dyn FnMut(usize) -> Result<(), Diagnostic>; 6],
    Result<Ordering, Diagnostic>,
    Result<(), Diagnostic>,
);

pub(super) const fn metadata_bytes() -> usize {
    // Old/new ranking buffers may coexist during geometric growth. Copied
    // string descendants remain in the caller's complete diagnostic bound.
    size_of::<OutputWorkspace<'static>>()
        + size_of::<SortWorkspace<'static>>()
        + 2 * ALTERNATIVES * size_of::<Rank<'static>>()
        + container_bytes()
        + crate::elaboration::diagnostics::spelling_distance_work_metadata_bytes()
}

const fn container_bytes() -> usize {
    // Pinned Vec growth starts at four slots for these nonzero element types.
    // Seven facts/five proposals can retain old four/new eight buffers together.
    // Name and preview vectors reserve their exact bounded counts; each edit
    // and evidence vector is created directly with one element.
    12 * size_of::<Fact>()
        + 12 * size_of::<Proposal>()
        + (ALTERNATIVES + PREVIEW_NAMES + 4) * size_of::<String>()
        + 4 * size_of::<Label>()
        + HINTS * (size_of::<SourceEdit>() + size_of::<usize>())
        + size_of::<Explanation>()
        + size_of::<rava_source::PresentationClipping>()
}

fn grow<T>(
    values: &Vec<T>,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    charge(2)?;
    let words = size_of::<T>().div_ceil(size_of::<usize>());
    if values.len() == values.capacity() {
        charge(
            values
                .len()
                .saturating_mul(words)
                .saturating_mul(3)
                .saturating_add(1),
        )?;
    }
    charge(words + 1)
}

fn copy(
    parts: &[&str],
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    let mut bytes = 0usize;
    for part in parts {
        charge(1)?;
        bytes = bytes.saturating_add(part.len());
    }
    charge(bytes.saturating_add(1))
}

pub(super) fn build(
    name_text: &str,
    namespace: &str,
    owner: &str,
    alternatives: Vec<String>,
    span: Span,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Diagnostic, Diagnostic> {
    charge(4)?;
    let mut e = Explanation::new(Reason::PackageName);
    e.assistance_truncated = alternatives.len() > ALTERNATIVES;
    grow::<Fact>(&e.facts, charge)?;
    copy(&[name_text, namespace], charge)?;
    name(&mut e, name_text, namespace, Some(span));

    charge(2)?;
    let count = alternatives.len().min(ALTERNATIVES);
    let mut names = Vec::with_capacity(count);
    for candidate in alternatives.iter().take(count) {
        charge(2)?;
        copy(&[candidate], charge)?;
        charge(size_of::<String>().div_ceil(size_of::<usize>()) + 1)?;
        names.push(candidate.clone());
    }
    grow::<Fact>(&e.facts, charge)?;
    copy(&[namespace, owner], charge)?;
    e.fact(
        FactValue::Alternatives {
            namespace: namespace.into(),
            owner: Some(owner.into()),
            names,
        },
        Some(span),
    );

    let mut ranked = Vec::new();
    for candidate in alternatives.iter().take(count) {
        charge(2)?;
        if let Some(distance) = crate::elaboration::diagnostics::spelling_distance_with_work(
            name_text, candidate, charge,
        )? {
            grow(&ranked, charge)?;
            ranked.push((distance, candidate));
        }
    }
    LinkedSymbols::sort_with_work(&mut ranked, charge, |a, b, charge| {
        charge(1)?;
        let order = a.0.cmp(&b.0);
        if order == Ordering::Equal {
            LinkedSymbols::compare_text_with_work(a.1, b.1, charge)
        } else {
            Ok(order)
        }
    })?;
    charge(3)?;
    let hints = ranked.len().min(HINTS);
    let unique_best = ranked.get(1).is_none_or(|next| next.0 != ranked[0].0);
    for (index, &(_, candidate)) in ranked.iter().take(hints).enumerate() {
        charge(3)?;
        grow::<Fact>(&e.facts, charge)?;
        copy(&[candidate, namespace], charge)?;
        let fact = e.fact(
            FactValue::Symbol {
                name: candidate.clone(),
                namespace: namespace.into(),
                value_type: None,
            },
            None,
        );
        grow(&e.proposals, charge)?;
        copy(
            &["Did you mean `", candidate, "` from `", owner, "`?"],
            charge,
        )?;
        copy(&[candidate], charge)?;
        charge(
            3 + size_of::<SourceEdit>().div_ceil(size_of::<usize>())
                + size_of::<Proposal>().div_ceil(size_of::<usize>()),
        )?;
        e.proposals.push(Proposal {
            kind: ProposalKind::Hint,
            preferred: index == 0 && unique_best,
            needs_ownership_check: true,
            message: format!("Did you mean `{candidate}` from `{owner}`?"),
            preview: String::new(),
            preview_changes: vec![],
            assumption: None,
            edits: vec![SourceEdit {
                span,
                replacement: candidate.clone(),
            }],
            evidence: vec![fact],
            validation: Some((ValidationScope::Constraint, ValidationResult::Incomplete)),
        });
    }
    charge(1)?;
    let help = if alternatives.is_empty() {
        copy(
            &[
                "No accessible ",
                namespace,
                " names are available in `",
                owner,
                "`. Check the import and the declaration's public visibility.",
            ],
            charge,
        )?;
        format!(
            "No accessible {namespace} names are available in `{owner}`. Check the import and the declaration's public visibility."
        )
    } else {
        charge(2)?;
        let count = alternatives.len().min(PREVIEW_NAMES);
        let mut previews = Vec::with_capacity(count);
        let mut bytes = count.saturating_sub(1).saturating_mul(2);
        for candidate in alternatives.iter().take(count) {
            charge(2)?;
            copy(&["`", candidate, "`"], charge)?;
            bytes = bytes.saturating_add(candidate.len()).saturating_add(2);
            charge(size_of::<String>().div_ceil(size_of::<usize>()) + 1)?;
            previews.push(format!("`{candidate}`"));
        }
        charge(bytes.saturating_add(count).saturating_add(1))?;
        let preview = previews.join(", ");
        copy(
            &[
                "Accessible ",
                namespace,
                " names in `",
                owner,
                "` include: ",
                &preview,
                ".",
            ],
            charge,
        )?;
        format!("Accessible {namespace} names in `{owner}` include: {preview}.")
    };
    copy(
        &["`", name_text, "` does not name a ", namespace, " here."],
        charge,
    )?;
    charge(
        16 + size_of::<Diagnostic>().div_ceil(size_of::<usize>())
            + size_of::<Explanation>().div_ceil(size_of::<usize>())
            + size_of::<Label>().div_ceil(size_of::<usize>()),
    )?;
    Ok(finish(
        "E_SCOPE",
        "R065",
        format!("`{name_text}` does not name a {namespace} here."),
        Some(span),
        e,
        help,
    ))
}

#[cfg(test)]
mod tests;
