//! Closed contracts for the verified Rava.Arguments source and its opaque carrier.
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

pub const MAX_ARGUMENTS: usize = 4096;
pub const MAX_ARGUMENT_BYTES: usize = 1_048_576;
pub const MAX_TOTAL_BYTES: usize = 1_048_576;
pub const ARGUMENTS_ROLE: u8 = 37;

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "arguments",
        code: 133,
        parameters: &[("from", "List<Bytes>")],
        result: "Outcome<Rava.Arguments.Arguments,Rava.Arguments.ArgumentIssue>",
        effects: 0,
    },
    Operation {
        name: "argument bytes",
        code: 134,
        parameters: &[("from", "Rava.Arguments.Arguments")],
        result: "List<Bytes>",
        effects: 0,
    },
    Operation {
        name: "argument strings",
        code: 135,
        parameters: &[("from", "Rava.Arguments.Arguments")],
        result: "Outcome<List<String>,Rava.Arguments.ArgumentIssue>",
        effects: 0,
    },
];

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

/// Identity admission belongs to the common Standard validator. This additionally
/// fixes the closed runtime representation used by capture and transfer.
pub fn validate_shape<S: Schema>(schema: &S, kind: u32) -> Result<(), VerificationError> {
    crate::standard::validate_pattern(schema, &Pattern::parse("Rava.Arguments.Arguments"), kind)?;
    let fields = schema
        .fields(kind)
        .ok_or_else(|| err(V::CollectionElementOrResultTypeMismatch))?;
    if schema.role(kind) != ARGUMENTS_ROLE || fields.len() != 1 || fields[0].0 != "values" {
        return Err(err(V::CollectionElementOrResultTypeMismatch));
    }
    crate::standard::validate_pattern(schema, &Pattern::parse("List<Bytes>"), fields[0].1)
}
