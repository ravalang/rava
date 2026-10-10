//! Closed contracts for the verified Rava.Random source and its opaque
//! Generator carrier (Design 64 section 2; Design 112, implementation notes).
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

/// A Generator's seed: exactly this many bytes.
pub const SEED_BYTES: usize = 32;
/// The most bytes one call generates (Design 64 `ENTROPY_CALL_MAX`).
pub const MAX_GENERATED_BYTES: u64 = 1_048_576;
/// The stream's end: a Generator's position runs from zero to 2^38.
pub const END_POSITION: u64 = 1 << 38;
pub const GENERATOR_ROLE: u8 = 38;

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "seeded generator",
        code: 140,
        parameters: &[("from", "Bytes")],
        result: "Outcome<Rava.Random.Generator,Rava.Random.RandomIssue>",
        effects: 0,
    },
    Operation {
        name: "generate bytes",
        code: 141,
        parameters: &[("count", "Nat"), ("using", "Rava.Random.Generator")],
        result: "Outcome<Rava.Random.GeneratedBytes,Rava.Random.RandomIssue>",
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
