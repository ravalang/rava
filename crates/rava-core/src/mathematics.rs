//! Numeric kernels of Design 71 and Design 118.
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "divide integers",
        code: 238,
        parameters: &[
            ("dividend", "Int"),
            ("divisor", "Int"),
            ("policy", "Rava.Mathematics.DivisionPolicy"),
        ],
        result: "Outcome<Rava.Mathematics.IntegerDivision,ArithmeticIssue>",
        effects: 0,
    },
    Operation {
        name: "greatest common divisor",
        code: 239,
        parameters: &[("of", "Int"), ("and", "Int")],
        result: "Nat",
        effects: 0,
    },
    Operation {
        name: "least common multiple",
        code: 240,
        parameters: &[("of", "Int"), ("and", "Int")],
        result: "Nat",
        effects: 0,
    },
    Operation {
        name: "integer power",
        code: 241,
        parameters: &[("base", "Int"), ("exponent", "Nat")],
        result: "Int",
        effects: 0,
    },
    Operation {
        name: "integer square root",
        code: 242,
        parameters: &[("of", "Nat")],
        result: "Nat",
        effects: 0,
    },
    Operation {
        name: "numerator",
        code: 243,
        parameters: &[("of", "Number")],
        result: "Int",
        effects: 0,
    },
    Operation {
        name: "denominator",
        code: 244,
        parameters: &[("of", "Number")],
        result: "Nat",
        effects: 0,
    },
    Operation {
        name: "number power",
        code: 245,
        parameters: &[("base", "Number"), ("exponent", "Int")],
        result: "Outcome<Number,ArithmeticIssue>",
        effects: 0,
    },
    Operation {
        name: "round to integer",
        code: 246,
        parameters: &[("value", "Number"), ("mode", "RoundingMode")],
        result: "Int",
        effects: 0,
    },
    Operation {
        name: "approximate subtract",
        code: 247,
        parameters: &[("of", "Float64"), ("minus", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate multiply",
        code: 248,
        parameters: &[("left", "Float64"), ("right", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate divide",
        code: 249,
        parameters: &[("dividend", "Float64"), ("divisor", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate negate",
        code: 250,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate absolute",
        code: 251,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate compare",
        code: 252,
        parameters: &[("left", "Float64"), ("right", "Float64")],
        result: "Option<Rava.Mathematics.Comparison>",
        effects: 0,
    },
    Operation {
        name: "exact number",
        code: 253,
        parameters: &[("value", "Float64")],
        result: "Outcome<Number,Rava.Mathematics.NonFiniteIssue>",
        effects: 0,
    },
    Operation {
        name: "approximate square root",
        code: 254,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate cube root",
        code: 255,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate exponential",
        code: 256,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate natural logarithm",
        code: 257,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate binary logarithm",
        code: 258,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate decimal logarithm",
        code: 259,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate power",
        code: 260,
        parameters: &[("base", "Float64"), ("exponent", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate sine",
        code: 261,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate cosine",
        code: 262,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate tangent",
        code: 263,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate arc sine",
        code: 264,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate arc cosine",
        code: 265,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate arc tangent",
        code: 266,
        parameters: &[("of", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate arc tangent of ratio",
        code: 267,
        parameters: &[("numerator", "Float64"), ("denominator", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate hypotenuse",
        code: 268,
        parameters: &[("of", "Float64"), ("and", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate pi",
        code: 269,
        parameters: &[],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate euler number",
        code: 270,
        parameters: &[],
        result: "Float64",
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
