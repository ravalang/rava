//! Numeric kernels of Design 71 and Design 118.
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "approximate total",
        code: 271,
        parameters: &[("in", "List<Float64>")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        name: "approximate average",
        code: 272,
        parameters: &[("in", "List<Float64>")],
        result: "Option<Float64>",
        effects: 0,
    },
    Operation {
        name: "approximate variance",
        code: 273,
        parameters: &[
            ("in", "List<Float64>"),
            ("policy", "Rava.Statistics.VariancePolicy"),
        ],
        result: "Option<Float64>",
        effects: 0,
    },
    Operation {
        name: "approximate standard deviation",
        code: 274,
        parameters: &[
            ("in", "List<Float64>"),
            ("policy", "Rava.Statistics.VariancePolicy"),
        ],
        result: "Option<Float64>",
        effects: 0,
    },
    Operation {
        name: "approximate median",
        code: 275,
        parameters: &[("in", "List<Float64>")],
        result: "Option<Float64>",
        effects: 0,
    },
    Operation {
        name: "approximate quantile",
        code: 276,
        parameters: &[
            ("in", "List<Float64>"),
            ("at", "Number"),
            ("policy", "Rava.Statistics.QuantilePolicy"),
        ],
        result: "Outcome<Option<Float64>,Rava.Statistics.QuantileIssue>",
        effects: 0,
    },
    Operation {
        name: "approximate minimum",
        code: 277,
        parameters: &[("in", "List<Float64>")],
        result: "Option<Float64>",
        effects: 0,
    },
    Operation {
        name: "approximate maximum",
        code: 278,
        parameters: &[("in", "List<Float64>")],
        result: "Option<Float64>",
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
