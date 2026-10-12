//! Closed contracts for the verified Rava.Environment source (Design 54,
//! section 3; Design 112, WP06). An EnvironmentGrant is a role-39 carrier
//! holding a host grant handle; its snapshot lives in the host.
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

pub const ENVIRONMENT_GRANT_ROLE: u8 = 39;
/// The Environment effect's bit (Design 112: bit 8, language 0.0.2).
pub const ENVIRONMENT_EFFECT: u16 = 1 << 8;
pub use rava_source::environment::{MAX_GRANT_BYTES, MAX_NAME_BYTES, MAX_NAMES, valid_name};

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "environment value",
        code: 142,
        parameters: &[
            ("named", "String"),
            ("using", "Rava.Environment.EnvironmentGrant"),
        ],
        result: "Outcome<Option<String>,Rava.Environment.EnvironmentIssue>",
        effects: ENVIRONMENT_EFFECT,
    },
    Operation {
        name: "narrow environment",
        code: 387,
        parameters: &[
            ("to", "List<String>"),
            ("from", "Rava.Environment.EnvironmentGrant"),
        ],
        result: "Outcome<Rava.Environment.EnvironmentGrant,Rava.Environment.EnvironmentIssue>",
        effects: ENVIRONMENT_EFFECT,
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
