//! Closed String-kernel contracts. These descriptors are not Core source bindings.
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "utf8 byte count",
        code: 117,
        parameters: &[("of", "String")],
        result: "Nat",
        effects: 0,
    },
    Operation {
        name: "scalar count",
        code: 118,
        parameters: &[("of", "String")],
        result: "Nat",
        effects: 0,
    },
    Operation {
        name: "grapheme count",
        code: 119,
        parameters: &[("of", "String")],
        result: "Nat",
        effects: 0,
    },
    Operation {
        name: "scalar at",
        code: 120,
        parameters: &[("in", "String"), ("at", "Index")],
        result: "Option<String>",
        effects: 0,
    },
    Operation {
        name: "grapheme at",
        code: 121,
        parameters: &[("in", "String"), ("at", "Index")],
        result: "Option<String>",
        effects: 0,
    },
    Operation {
        name: "slice scalars",
        code: 122,
        parameters: &[("from", "String"), ("range", "Rava.String.ScalarRange")],
        result: "Outcome<String,Rava.String.StringRangeIssue>",
        effects: 0,
    },
    Operation {
        name: "slice graphemes",
        code: 123,
        parameters: &[("from", "String"), ("range", "Rava.String.GraphemeRange")],
        result: "Outcome<String,Rava.String.StringRangeIssue>",
        effects: 0,
    },
    Operation {
        name: "scalars",
        code: 124,
        parameters: &[("of", "String")],
        result: "List<String>",
        effects: 0,
    },
    Operation {
        name: "graphemes",
        code: 125,
        parameters: &[("of", "String")],
        result: "List<String>",
        effects: 0,
    },
    Operation {
        name: "word segments",
        code: 126,
        parameters: &[("of", "String")],
        result: "List<String>",
        effects: 0,
    },
    Operation {
        name: "words",
        code: 127,
        parameters: &[("of", "String")],
        result: "List<String>",
        effects: 0,
    },
    Operation {
        name: "find substring",
        code: 128,
        parameters: &[
            ("in", "String"),
            ("matching", "String"),
            ("starting", "Index"),
        ],
        result: "Outcome<Option<Rava.String.ScalarRange>,Rava.String.StringSearchIssue>",
        effects: 0,
    },
    Operation {
        name: "normalize string",
        code: 129,
        parameters: &[
            ("from", "String"),
            ("form", "Rava.String.NormalizationForm"),
        ],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "uppercase string",
        code: 130,
        parameters: &[("from", "String")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "lowercase string",
        code: 131,
        parameters: &[("from", "String")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "fold string case",
        code: 132,
        parameters: &[("from", "String")],
        result: "String",
        effects: 0,
    },
    // Design 72's text operations.
    Operation {
        name: "split string",
        code: 200,
        parameters: &[("of", "String"), ("separator", "String")],
        result: "List<String>",
        effects: 0,
    },
    Operation {
        name: "split string once",
        code: 201,
        parameters: &[("of", "String"), ("separator", "String")],
        result: "Option<Pair<String,String>>",
        effects: 0,
    },
    Operation {
        name: "split lines",
        code: 202,
        parameters: &[("of", "String")],
        result: "List<String>",
        effects: 0,
    },
    Operation {
        name: "trim whitespace",
        code: 203,
        parameters: &[("from", "String")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "trim leading whitespace",
        code: 204,
        parameters: &[("from", "String")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "trim trailing whitespace",
        code: 205,
        parameters: &[("from", "String")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "remove prefix",
        code: 206,
        parameters: &[("from", "String"), ("prefix", "String")],
        result: "Option<String>",
        effects: 0,
    },
    Operation {
        name: "remove suffix",
        code: 207,
        parameters: &[("from", "String"), ("suffix", "String")],
        result: "Option<String>",
        effects: 0,
    },
    Operation {
        name: "has prefix",
        code: 208,
        parameters: &[("in", "String"), ("prefix", "String")],
        result: "Bool",
        effects: 0,
    },
    Operation {
        name: "has suffix",
        code: 209,
        parameters: &[("in", "String"), ("suffix", "String")],
        result: "Bool",
        effects: 0,
    },
    Operation {
        name: "replace all",
        code: 210,
        parameters: &[("in", "String"), ("matching", "String"), ("with", "String")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "replace first",
        code: 211,
        parameters: &[("in", "String"), ("matching", "String"), ("with", "String")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "join strings",
        code: 212,
        parameters: &[("in", "List<String>"), ("separator", "String")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "repeat string",
        code: 213,
        parameters: &[("value", "String"), ("times", "Nat")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "pad start",
        code: 214,
        parameters: &[("value", "String"), ("to", "Nat"), ("filler", "String")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "pad end",
        code: 215,
        parameters: &[("value", "String"), ("to", "Nat"), ("filler", "String")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "reverse graphemes",
        code: 216,
        parameters: &[("of", "String")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "equal ignoring case",
        code: 217,
        parameters: &[("left", "String"), ("right", "String")],
        result: "Bool",
        effects: 0,
    },
    Operation {
        name: "find ignoring case",
        code: 218,
        parameters: &[
            ("in", "String"),
            ("matching", "String"),
            ("starting", "Index"),
        ],
        result: "Outcome<Option<Rava.String.ScalarRange>,Rava.String.StringSearchIssue>",
        effects: 0,
    },
    // Design 72's number spellings.
    Operation {
        name: "parse integer",
        code: 219,
        parameters: &[("from", "String")],
        result: "Outcome<Int,Rava.String.IntegerParseIssue>",
        effects: 0,
    },
    Operation {
        name: "parse natural",
        code: 220,
        parameters: &[("from", "String")],
        result: "Outcome<Nat,Rava.String.NaturalParseIssue>",
        effects: 0,
    },
    Operation {
        name: "parse number",
        code: 221,
        parameters: &[("from", "String")],
        result: "Outcome<Number,Rava.String.NumberParseIssue>",
        effects: 0,
    },
    Operation {
        name: "render integer",
        code: 222,
        parameters: &[("value", "Int"), ("base", "Rava.String.NumberBase")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "render natural",
        code: 223,
        parameters: &[("value", "Nat"), ("base", "Rava.String.NumberBase")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "render fraction",
        code: 224,
        parameters: &[("value", "Number")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "render decimal",
        code: 225,
        parameters: &[("value", "Number"), ("places", "Nat")],
        result: "Outcome<String,Rava.String.DecimalRenderingIssue>",
        effects: 0,
    },
    Operation {
        name: "render strings",
        code: 399,
        parameters: &[("in", "List<String>")],
        result: "String",
        effects: 0,
    },
];

/// Whether `code` names a String kernel: 117–132, Design 72's text
/// operations and number spellings, 200–225, and the readable list form, 399.
pub fn is_operation(code: u32) -> bool {
    (117..=132).contains(&code) || (200..=225).contains(&code) || code == 399
}

/// Validate source-owned nominal carriers and existing Core wrappers at both boundaries.
pub fn validate_operation<S: Schema>(
    s: &S,
    code: u32,
    args: &[u32],
    out: u32,
) -> Result<(), VerificationError> {
    let op = OPERATIONS
        .iter()
        .find(|o| o.code == code)
        .ok_or_else(|| err(V::UnknownCollectionOperation))?;
    if args.len() != op.parameters.len() {
        return Err(err(V::CollectionArgumentCountMismatch));
    }
    for ((_, pattern), kind) in op.parameters.iter().zip(args) {
        check(s, &Pattern::parse(pattern), *kind)?;
    }
    check(s, &Pattern::parse(op.result), out)
}

fn check<S: Schema>(s: &S, p: &Pattern, k: u32) -> Result<(), VerificationError> {
    crate::standard::validate_pattern(s, p, k)
}
