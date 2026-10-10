//! Closed contracts of the bundled Rava.Bytes kernels (Design 72 decision 7):
//! inspection, slicing, construction and search of
//! Bytes and their UTF-8 decoding, codes 226–234. These descriptors are not Core source bindings.
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "byte count",
        code: 226,
        parameters: &[("of", "Bytes")],
        result: "Nat",
        effects: 0,
    },
    Operation {
        name: "byte at",
        code: 227,
        parameters: &[("in", "Bytes"), ("at", "Index")],
        result: "Option<Nat>",
        effects: 0,
    },
    Operation {
        name: "slice bytes",
        code: 228,
        parameters: &[("from", "Bytes"), ("range", "Rava.Bytes.ByteRange")],
        result: "Outcome<Bytes,Rava.Bytes.ByteRangeIssue>",
        effects: 0,
    },
    Operation {
        name: "bytes",
        code: 229,
        parameters: &[("from", "List<Nat>")],
        result: "Outcome<Bytes,Rava.Bytes.ByteValueIssue>",
        effects: 0,
    },
    Operation {
        name: "byte list",
        code: 230,
        parameters: &[("of", "Bytes")],
        result: "List<Nat>",
        effects: 0,
    },
    Operation {
        name: "concatenate bytes",
        code: 231,
        parameters: &[("left", "Bytes"), ("right", "Bytes")],
        result: "Bytes",
        effects: 0,
    },
    Operation {
        name: "find bytes",
        code: 232,
        parameters: &[
            ("in", "Bytes"),
            ("matching", "Bytes"),
            ("starting", "Index"),
        ],
        result: "Outcome<Option<Rava.Bytes.ByteRange>,Rava.Bytes.ByteSearchIssue>",
        effects: 0,
    },
    // UTF-8 decoding (Design 72 decision 8).
    Operation {
        name: "decode utf8 lossy",
        code: 233,
        parameters: &[("from", "Bytes")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "decode utf8 chunk",
        code: 234,
        parameters: &[("from", "Bytes"), ("using", "Rava.Bytes.Utf8Decoder")],
        result: "Outcome<Rava.Bytes.DecodedChunk,Rava.Bytes.Utf8ChunkIssue>",
        effects: 0,
    },
];

/// Whether `code` names a Rava.Bytes kernel.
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
