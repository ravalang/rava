//! Decisions from text, images and JSON through a provider grant, and checked images.
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

const NETWORK: u16 = 4;

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "decide",
        code: 442,
        parameters: &[
            ("questions", "List<Rava.Decisions.Question>"),
            ("from", "List<Rava.Decisions.Evidence>"),
            ("using", "ProviderGrant"),
        ],
        result: "Outcome<Rava.Decisions.Decisions,Rava.Decisions.DecisionIssue>",
        effects: NETWORK,
    },
    Operation {
        name: "decode image",
        code: 443,
        parameters: &[("from", "Bytes")],
        result: "Outcome<Rava.Decisions.Image,Rava.Decisions.ImageIssue>",
        effects: 0,
    },
];

pub fn is_operation(code: u32) -> bool {
    (442..=443).contains(&code)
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
