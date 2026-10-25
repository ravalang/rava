//! Closed contract of the bundled Rava.Text kernel (Design 72 decision 9):
//! paragraph projection and metadata-preserving composition.
//! This descriptor is not a Core source binding.
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "paragraph strings",
        code: 235,
        parameters: &[("of", "Text")],
        result: "List<String>",
        effects: 0,
    },
    Operation {
        name: "join text",
        code: 469,
        parameters: &[("from", "List<Text>")],
        result: "Text",
        effects: 0,
    },
];

/// Whether `code` names a Rava.Text kernel.
pub fn is_operation(code: u32) -> bool {
    OPERATIONS.iter().any(|operation| operation.code == code)
}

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
