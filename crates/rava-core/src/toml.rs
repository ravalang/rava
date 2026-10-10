//! TOML values and codecs (Design 123).
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "parse toml",
        code: 326,
        parameters: &[("from", "String")],
        result: "Outcome<Rava.Toml.TomlDocument,Rava.Toml.TomlIssue>",
        effects: 0,
    },
    Operation {
        name: "render toml",
        code: 327,
        parameters: &[("value", "Rava.Toml.TomlDocument")],
        result: "Outcome<String,Rava.Toml.TomlIssue>",
        effects: 0,
    },
];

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
