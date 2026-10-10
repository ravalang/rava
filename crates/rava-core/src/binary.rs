//! Binary representations and strict text encodings (Design 119).
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "encode hex",
        code: 279,
        parameters: &[("from", "Bytes"), ("lettercase", "Rava.Binary.HexCase")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "decode hex",
        code: 280,
        parameters: &[("from", "String")],
        result: "Outcome<Bytes,Rava.Binary.HexIssue>",
        effects: 0,
    },
    Operation {
        name: "encode base64",
        code: 281,
        parameters: &[
            ("from", "Bytes"),
            ("alphabet", "Rava.Binary.Base64Alphabet"),
            ("padding", "Rava.Binary.Base64Padding"),
        ],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "decode base64",
        code: 282,
        parameters: &[
            ("from", "String"),
            ("alphabet", "Rava.Binary.Base64Alphabet"),
            ("padding", "Rava.Binary.Base64Padding"),
        ],
        result: "Outcome<Bytes,Rava.Binary.Base64Issue>",
        effects: 0,
    },
    Operation {
        name: "write integer",
        code: 283,
        parameters: &[
            ("value", "Int"),
            ("width", "Rava.Binary.IntegerWidth"),
            ("signedness", "Rava.Binary.Signedness"),
            ("order", "Rava.Binary.ByteOrder"),
        ],
        result: "Outcome<Bytes,Rava.Binary.IntegerEncodingIssue>",
        effects: 0,
    },
    Operation {
        name: "read integer",
        code: 284,
        parameters: &[
            ("from", "Bytes"),
            ("width", "Rava.Binary.IntegerWidth"),
            ("signedness", "Rava.Binary.Signedness"),
            ("order", "Rava.Binary.ByteOrder"),
        ],
        result: "Outcome<Int,Rava.Binary.BinarySizeIssue>",
        effects: 0,
    },
    Operation {
        name: "write float",
        code: 285,
        parameters: &[("value", "Float64"), ("order", "Rava.Binary.ByteOrder")],
        result: "Bytes",
        effects: 0,
    },
    Operation {
        name: "read float",
        code: 286,
        parameters: &[("from", "Bytes"), ("order", "Rava.Binary.ByteOrder")],
        result: "Outcome<Float64,Rava.Binary.BinarySizeIssue>",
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
