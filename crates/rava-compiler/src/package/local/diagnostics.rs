//! Original-source evidence for local graph capture and normalization.
use rava_source::{
    Diagnostic, SourceSnapshot, Span,
    diagnostic::{Explanation, FactValue, Reason},
};

pub(crate) fn input(
    source: Option<&SourceSnapshot>,
    span: Option<Span>,
    operation: &str,
    requirement: &str,
) -> Diagnostic {
    let mut explanation = Explanation::new(Reason::PackageInput);
    explanation.fact(FactValue::Operation(operation.into()), span);
    explanation.fact(
        FactValue::Source {
            name: source
                .map_or("local package inputs", SourceSnapshot::name)
                .into(),
            byte_offset: None,
            byte_length: None,
        },
        span,
    );
    super::super::diagnostics::requirement(&mut explanation, "R065", requirement, span);
    super::super::diagnostics::finish(
        "E_MANIFEST",
        "R065",
        requirement,
        span,
        explanation,
        "Update the selected manifest or source input, then capture the local package graph again.",
    )
}

pub(super) fn limit(
    resource: &str,
    maximum: usize,
    observed: usize,
    span: Option<Span>,
) -> Diagnostic {
    super::super::diagnostics::limit(resource, maximum as u64, observed as u64, span)
}
