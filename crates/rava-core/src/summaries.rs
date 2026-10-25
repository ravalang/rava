//! The private operation behind Rava.Summary's per-call controls.
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

pub const OPERATIONS: &[Operation] = &[Operation {
    code: 471,
    name: "summarize",
    parameters: &[
        ("from", "Text"),
        ("using", "TextProvider"),
        ("style", "SummaryStyle"),
        ("length", "SummaryLength"),
        ("focus", "String"),
    ],
    result: "Outcome<Summary,TextServiceIssue>",
    effects: 4,
}];

pub fn validate_operation<S: Schema>(
    schema: &S,
    code: u32,
    args: &[u32],
    out: u32,
) -> Result<(), VerificationError> {
    let operation = OPERATIONS
        .iter()
        .find(|operation| operation.code == code)
        .ok_or_else(|| err(V::UnknownCollectionOperation))?;
    if args.len() != operation.parameters.len() {
        return Err(err(V::CollectionArgumentCountMismatch));
    }
    for ((_, pattern), kind) in operation.parameters.iter().zip(args) {
        crate::standard::validate_pattern(schema, &Pattern::parse(pattern), *kind)?;
    }
    crate::standard::validate_pattern(schema, &Pattern::parse(operation.result), out)
}
