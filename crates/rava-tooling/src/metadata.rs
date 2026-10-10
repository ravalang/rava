//! Checked compiler facts joined with source-owned operation documentation.
//!
//! Comments supply documentation and examples; they never supply a signature,
//! nominal identity, visibility, availability or execution result.
pub use rava_compiler::metadata::{CanonicalError, canonical_json};
mod admission;
pub mod editor;
pub mod examples;
pub mod export;
pub mod parser;
pub mod reader;
pub mod source_map;

use rava_source::diagnostic::{Explanation, FactValue, Reason};
use rava_source::{Diagnostic, SourceSnapshot, Span};

pub const MAX_BLOCK_BYTES: usize = 64 * 1024;
pub const MAX_BLOCKS: usize = 16_384;
pub const MAX_SYMBOLS: usize = 16_384;
pub const MAX_EXAMPLES_PER_DECLARATION: usize = 32;
pub const MAX_EXAMPLES: usize = 1024;
pub const MAX_EXAMPLE_BYTES: usize = 64 * 1024;
pub const MAX_EXAMPLE_TOTAL_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_TESTS: usize = 4096;
pub const MAX_EXPORT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_TYPES: usize = 65_536;

pub const SECTIONS: [&str; 12] = [
    "meaning",
    "origin",
    "absence",
    "failure",
    "faults",
    "authority",
    "lifecycle",
    "cancellation",
    "cost",
    "interoperability",
    "compatibility",
    "verification",
];

fn diagnostic(source: &SourceSnapshot, span: Span, reason: Reason, detail: &str) -> Diagnostic {
    let mut explanation = Explanation::new(reason);
    explanation.fact(
        FactValue::Source {
            name: source.name().into(),
            byte_offset: Some(span.range().start),
            byte_length: Some(span.range().len()),
        },
        Some(span),
    );
    explanation.fact(
        FactValue::Requirement {
            rule: "Design 59".into(),
            detail: detail.into(),
        },
        Some(span),
    );
    Diagnostic::at("E_METADATA", "Design 59", detail, span).explained(explanation)
}

fn limit(
    source: &SourceSnapshot,
    span: Span,
    name: &str,
    maximum: usize,
    observed: usize,
) -> Diagnostic {
    let mut explanation = Explanation::new(Reason::MetadataLimit);
    explanation.fact(
        FactValue::Source {
            name: source.name().into(),
            byte_offset: Some(span.range().start),
            byte_length: Some(span.range().len()),
        },
        Some(span),
    );
    explanation.fact(
        FactValue::Budget {
            name: name.into(),
            maximum: Some(maximum as u64),
            observed: Some(observed as u64),
        },
        Some(span),
    );
    Diagnostic::at(
        "E_METADATA",
        "Design 59",
        format!("The {name} exceed the metadata limit of {maximum}."),
        span,
    )
    .explained(explanation)
}

/// Counters belong to one request, including all selected source modules.
#[derive(Clone, Debug, Default)]
pub struct RequestBudget {
    blocks: usize,
    examples: usize,
    example_bytes: usize,
}

mod retention;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod export_tests;
