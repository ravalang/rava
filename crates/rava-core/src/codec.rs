//! Closed codec mechanisms behind the imported Rava.Codec and Rava.Json modules.
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "integral number",
        code: 136,
        parameters: &[("value", "Number")],
        result: "Option<Int>",
        effects: 0,
    },
    Operation {
        name: "check tree limits",
        code: 137,
        parameters: &[("value", "DataTree"), ("within", "Rava.Codec.TreeLimits")],
        result: "Outcome<Unit,Rava.Failure.Failure<Rava.Codec.FieldIssue,Rava.Codec.CodecContext>>",
        effects: 0,
    },
    Operation {
        name: "json tree",
        code: 138,
        parameters: &[("from", "Json")],
        result: "DataTree",
        effects: 0,
    },
    Operation {
        name: "make json",
        code: 139,
        parameters: &[("from", "DataTree")],
        result: "Json",
        effects: 0,
    },
];

/// Check actual referenced types and their complete, origin-bound layouts.
pub fn validate_operation<S: Schema>(
    schema: &S,
    code: u32,
    arguments: &[u32],
    output: u32,
) -> Result<(), VerificationError> {
    let operation = OPERATIONS
        .iter()
        .find(|operation| operation.code == code)
        .ok_or_else(|| err(V::UnknownCollectionOperation))?;
    if arguments.len() != operation.parameters.len() {
        return Err(err(V::CollectionArgumentCountMismatch));
    }
    for ((_, pattern), kind) in operation.parameters.iter().zip(arguments) {
        crate::standard::validate_pattern(schema, &Pattern::parse(pattern), *kind)?;
    }
    crate::standard::validate_pattern(schema, &Pattern::parse(operation.result), output)
}
