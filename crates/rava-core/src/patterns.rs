//! Bounded Unicode patterns and checked replacements (Designs 73/120).
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};
pub const PATTERN_ROLE: u8 = 51;
pub const REPLACEMENT_ROLE: u8 = 52;
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "compile pattern",
        code: 287,
        parameters: &[("from", "String")],
        result: "Outcome<Rava.Pattern.Pattern,Rava.Pattern.PatternIssue>",
        effects: 0,
    },
    Operation {
        name: "pattern source",
        code: 288,
        parameters: &[("of", "Rava.Pattern.Pattern")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "group names",
        code: 289,
        parameters: &[("of", "Rava.Pattern.Pattern")],
        result: "List<Option<String>>",
        effects: 0,
    },
    Operation {
        name: "has match",
        code: 290,
        parameters: &[("in", "String"), ("using", "Rava.Pattern.Pattern")],
        result: "Bool",
        effects: 0,
    },
    Operation {
        name: "first match",
        code: 291,
        parameters: &[
            ("in", "String"),
            ("using", "Rava.Pattern.Pattern"),
            ("starting", "Index"),
        ],
        result: "Outcome<Option<Rava.Pattern.Match>,Rava.String.StringSearchIssue>",
        effects: 0,
    },
    Operation {
        name: "all matches",
        code: 292,
        parameters: &[("in", "String"), ("using", "Rava.Pattern.Pattern")],
        result: "List<Rava.Pattern.Match>",
        effects: 0,
    },
    Operation {
        name: "split by pattern",
        code: 293,
        parameters: &[("of", "String"), ("using", "Rava.Pattern.Pattern")],
        result: "List<String>",
        effects: 0,
    },
    Operation {
        name: "replacement",
        code: 294,
        parameters: &[("for", "Rava.Pattern.Pattern"), ("template", "String")],
        result: "Outcome<Rava.Pattern.Replacement,Rava.Pattern.ReplacementIssue>",
        effects: 0,
    },
    Operation {
        name: "replacement pattern",
        code: 295,
        parameters: &[("of", "Rava.Pattern.Replacement")],
        result: "Rava.Pattern.Pattern",
        effects: 0,
    },
    Operation {
        name: "replacement template",
        code: 296,
        parameters: &[("of", "Rava.Pattern.Replacement")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "replace all matches",
        code: 297,
        parameters: &[("in", "String"), ("using", "Rava.Pattern.Replacement")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "replace first match",
        code: 298,
        parameters: &[("in", "String"), ("using", "Rava.Pattern.Replacement")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "splice matches",
        code: 299,
        parameters: &[
            ("in", "String"),
            ("using", "Rava.Pattern.Pattern"),
            ("with", "List<String>"),
        ],
        result: "String",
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
