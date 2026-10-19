//! Immutable resource queries supply the existing Core arity, kind and opacity.
use super::*;
use crate::package::local::LinkedSymbols;
use std::{cmp::Ordering, slice};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::elaboration::checked_rows) struct Facts {
    pub(in crate::elaboration::checked_rows) arity: usize,
    pub(in crate::elaboration::checked_rows) kind: SymbolKind,
    pub(in crate::elaboration::checked_rows) opaque: bool,
}

// Resource names retain precedence. This fallback reproduces builtin_arity's
// remaining vocabulary, followed by tree::role with Codec already admitted.
const FALLBACK: &[(&str, usize, bool)] = &[
    ("Option", 1, false),
    ("List", 1, false),
    ("Set", 1, true),
    ("Assessment", 1, false),
    ("RuleViolation", 1, false),
    ("DuplicateKey", 1, false),
    ("Codec", 1, false),
    ("Outcome", 2, false),
    ("Pair", 2, false),
    ("Dictionary", 2, true),
    ("Group", 2, false),
    ("Nat", 0, false),
    ("Index", 0, false),
    ("Position", 0, false),
    ("ArithmeticIssue", 0, false),
    ("RangeIssue", 0, false),
    ("Concern", 0, false),
    ("RuleEvidence", 0, false),
    ("Text", 0, false),
    ("AssessmentIssue", 0, false),
    ("DataNode", 0, false),
    ("DataTree", 0, false),
    ("Json", 0, true),
    ("FiniteDecimal", 0, false),
    ("Selector", 0, true),
    ("SelectorStep", 0, false),
    ("SelectorError", 0, false),
    ("SelectionAmbiguity", 0, false),
    ("TreeSchema", 0, false),
    ("ValidatedTree", 0, false),
    ("SchemaDiagnostic", 0, false),
    ("SelectorIssue", 0, false),
    ("SelectionIssue", 0, false),
    ("SchemaIssue", 0, false),
    ("JsonIssue", 0, false),
];

type Workspace<'a> = (
    &'a str,
    &'a [rava_core::resources::Shape],
    &'a [usize],
    &'a rava_core::resources::Shape,
    slice::Iter<'a, (&'a str, usize, bool)>,
    slice::Iter<'a, &'a str>,
    [&'a str; 2],
    [usize; 10],
    [Facts; 2],
    Option<Facts>,
    Option<&'a rava_core::resources::Shape>,
    Ordering,
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Result<Option<&'a rava_core::resources::Shape>, Diagnostic>,
    Result<Option<Facts>, Diagnostic>,
);

pub(in crate::elaboration::checked_rows) const fn workspace_bytes() -> usize {
    size_of::<Workspace<'static>>() + LinkedSymbols::query_work_metadata_bytes()
}

const RESOURCE_COUNT: usize = rava_core::resources::SHAPES.len();

const fn resource_name_before(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    let mut index = 0;
    while index < left.len() && index < right.len() {
        if left[index] != right[index] {
            return left[index] < right[index];
        }
        index += 1;
    }
    left.len() < right.len()
}

const fn resource_ordinals() -> [usize; RESOURCE_COUNT] {
    let shapes = rava_core::resources::SHAPES;
    let mut ordinals = [0; RESOURCE_COUNT];
    let mut inserted = 0;
    while inserted < shapes.len() {
        let mut index = inserted;
        while index > 0
            && resource_name_before(shapes[inserted].name, shapes[ordinals[index - 1]].name)
        {
            ordinals[index] = ordinals[index - 1];
            index -= 1;
        }
        ordinals[index] = inserted;
        inserted += 1;
    }
    let mut index = 1;
    while index < ordinals.len() {
        assert!(
            resource_name_before(
                shapes[ordinals[index - 1]].name,
                shapes[ordinals[index]].name
            ),
            "Core resource shape names are unique."
        );
        index += 1;
    }
    ordinals
}

// Compile-time derived ordinals borrow the sole original catalog; queries have
// no copied resource owner or mutable lookup state.
static RESOURCE_ORDINALS: [usize; RESOURCE_COUNT] = resource_ordinals();

fn resource(
    name: &str,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<&'static rava_core::resources::Shape>, Diagnostic> {
    charge(3)?;
    let shapes = crate::elaboration::resources::semantic_shapes();
    let ordinals = &RESOURCE_ORDINALS;
    let (mut start, mut end) = (0, ordinals.len());
    while start < end {
        charge(6)?;
        let middle = start + (end - start) / 2;
        let shape = &shapes[ordinals[middle]];
        match LinkedSymbols::compare_text_with_work(shape.name, name, charge)? {
            Ordering::Less => start = middle + 1,
            Ordering::Greater => end = middle,
            Ordering::Equal => {
                charge(2)?;
                return Ok(Some(shape));
            }
        }
    }
    charge(1)?;
    Ok(None)
}

pub(in crate::elaboration::checked_rows) fn query(
    name: &str,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<Facts>, Diagnostic> {
    charge(2)?;
    if let Some(shape) = resource(name, charge)? {
        // kind is compiled static vocabulary; admit its entire match before
        // inspecting it. Private carriers preserve their ordinary opacity.
        charge(4usize.saturating_mul(shape.kind.len()).saturating_add(4))?;
        let kind = match shape.kind {
            "record" => SymbolKind::Record,
            "variant" => SymbolKind::Variant,
            _ => SymbolKind::Builtin,
        };
        let mut opaque = shape.kind == "opaque";
        const PRIVATE: &[&str] = &["Set", "Dictionary", "Selector", "Json"];
        for private in PRIVATE {
            charge(1)?;
            opaque |=
                LinkedSymbols::compare_text_with_work(name, private, charge)? == Ordering::Equal;
        }
        charge(3)?;
        return Ok(Some(Facts {
            arity: shape.generics.len(),
            kind,
            opaque,
        }));
    }
    for candidate in FALLBACK {
        charge(2)?;
        if LinkedSymbols::compare_text_with_work(candidate.0, name, charge)? == Ordering::Equal {
            charge(3)?;
            return Ok(Some(Facts {
                arity: candidate.1,
                kind: SymbolKind::Builtin,
                opaque: candidate.2,
            }));
        }
    }
    const VALIDATED: &str = "$Validated:";
    charge(2)?;
    if name.len() >= VALIDATED.len() {
        for index in 0..VALIDATED.len() {
            charge(3)?;
            if name.as_bytes()[index] != VALIDATED.as_bytes()[index] {
                return Ok(None);
            }
        }
        charge(3)?;
        return Ok(Some(Facts {
            arity: 1,
            kind: SymbolKind::Builtin,
            opaque: false,
        }));
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
