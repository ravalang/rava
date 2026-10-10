//! Strict URLs and HTTP protocol values (Designs 74/121).
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "parse url",
        code: 300,
        parameters: &[("from", "String")],
        result: "Outcome<Rava.Url.Url,Rava.Url.ParseUrlIssue>",
        effects: 0,
    },
    Operation {
        name: "resolve url",
        code: 301,
        parameters: &[("reference", "String"), ("against", "Rava.Url.Url")],
        result: "Outcome<Rava.Url.Url,Rava.Url.ResolveUrlIssue>",
        effects: 0,
    },
    Operation {
        name: "render url",
        code: 302,
        parameters: &[("value", "Rava.Url.Url")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "components",
        code: 303,
        parameters: &[("of", "Rava.Url.Url")],
        result: "Rava.Url.UrlComponents",
        effects: 0,
    },
    Operation {
        name: "append path segment",
        code: 304,
        parameters: &[("to", "Rava.Url.Url"), ("segment", "String")],
        result: "Outcome<Rava.Url.Url,Rava.Url.SegmentIssue>",
        effects: 0,
    },
    Operation {
        name: "append query parameter",
        code: 305,
        parameters: &[
            ("to", "Rava.Url.Url"),
            ("name", "String"),
            ("value", "String"),
        ],
        result: "Rava.Url.Url",
        effects: 0,
    },
    Operation {
        name: "replace query parameters",
        code: 306,
        parameters: &[
            ("in", "Rava.Url.Url"),
            ("with", "List<Pair<String,String>>"),
        ],
        result: "Rava.Url.Url",
        effects: 0,
    },
    Operation {
        name: "replace fragment",
        code: 307,
        parameters: &[("in", "Rava.Url.Url"), ("with", "Option<String>")],
        result: "Rava.Url.Url",
        effects: 0,
    },
    Operation {
        name: "normalized url",
        code: 308,
        parameters: &[("of", "Rava.Url.Url")],
        result: "Rava.Url.Url",
        effects: 0,
    },
    Operation {
        name: "percent encode",
        code: 309,
        parameters: &[("from", "Bytes"), ("set", "Rava.Url.EncodeSet")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "percent decode",
        code: 310,
        parameters: &[("from", "String")],
        result: "Outcome<Bytes,Rava.Url.PercentIssue>",
        effects: 0,
    },
    Operation {
        name: "percent decode string",
        code: 311,
        parameters: &[("from", "String")],
        result: "Outcome<String,Rava.Url.EscapedTextIssue>",
        effects: 0,
    },
    Operation {
        name: "encode form",
        code: 312,
        parameters: &[("from", "List<Pair<String,String>>")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "decode form",
        code: 313,
        parameters: &[("from", "String")],
        result: "Outcome<List<Pair<String,String>>,Rava.Url.EscapedTextIssue>",
        effects: 0,
    },
    Operation {
        name: "query parameters",
        code: 314,
        parameters: &[("of", "Rava.Url.Url")],
        result: "Outcome<List<Pair<String,String>>,Rava.Url.QueryIssue>",
        effects: 0,
    },
    Operation {
        name: "header name",
        code: 315,
        parameters: &[("from", "String")],
        result: "Outcome<Rava.Http.HeaderName,Rava.Http.HeaderNameIssue>",
        effects: 0,
    },
    Operation {
        name: "header name text",
        code: 316,
        parameters: &[("value", "Rava.Http.HeaderName")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "header value",
        code: 317,
        parameters: &[("from", "String")],
        result: "Outcome<Rava.Http.HeaderValue,Rava.Http.HeaderValueIssue>",
        effects: 0,
    },
    Operation {
        name: "header value text",
        code: 318,
        parameters: &[("value", "Rava.Http.HeaderValue")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "cookie",
        code: 319,
        parameters: &[("name", "String"), ("value", "String")],
        result: "Outcome<Rava.Http.Cookie,Rava.Http.CookieIssue>",
        effects: 0,
    },
    Operation {
        name: "cookie name",
        code: 320,
        parameters: &[("of", "Rava.Http.Cookie")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "cookie value",
        code: 321,
        parameters: &[("of", "Rava.Http.Cookie")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "cookie header",
        code: 322,
        parameters: &[("from", "List<Rava.Http.Cookie>")],
        result: "Rava.Http.HeaderValue",
        effects: 0,
    },
    Operation {
        name: "parse cookie header",
        code: 323,
        parameters: &[("from", "Rava.Http.HeaderValue")],
        result: "Outcome<List<Rava.Http.Cookie>,Rava.Http.CookieHeaderIssue>",
        effects: 0,
    },
];
pub const URL_OPERATIONS: &[Operation] = OPERATIONS.split_at(15).0;
pub const HTTP_OPERATIONS: &[Operation] = OPERATIONS.split_at(15).1;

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
