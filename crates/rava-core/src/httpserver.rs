//! Verified HTTP server contracts shared by both execution engines.
use crate::{
    VerificationError,
    resources::{Operation, Schema},
};
pub const LISTENER_ROLE: u8 = 60;
pub const SERVE: Operation = Operation {
    code: 444,
    name: "serve",
    parameters: &[
        ("on", "Rava.HttpServer.HttpListener"),
        ("with", "C"),
        ("handling", "H"),
    ],
    result: "Outcome<Rava.HttpServer.ServeReport,Rava.HttpServer.ServerIssue>",
    effects: 4,
};
pub const OPERATIONS: &[Operation] = &[
    Operation {
        code: 445,
        name: "server addresses",
        parameters: &[("of", "Rava.HttpServer.HttpListener")],
        result: "Outcome<List<String>,Rava.HttpServer.ServerIssue>",
        effects: 4,
    },
    Operation {
        code: 446,
        name: "accept request",
        parameters: &[
            ("on", "Rava.HttpServer.HttpListener"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.HttpServer.Acceptance,Rava.HttpServer.ServerIssue>",
        effects: 4,
    },
    Operation {
        code: 447,
        name: "respond",
        parameters: &[
            ("to", "Rava.HttpServer.Reply"),
            ("with", "Rava.HttpServer.Response"),
        ],
        result: "Outcome<Unit,Rava.HttpServer.ServerIssue>",
        effects: 4,
    },
    Operation {
        code: 448,
        name: "discard reply",
        parameters: &[("reply", "Rava.HttpServer.Reply")],
        result: "Outcome<Unit,Rava.HttpServer.ServerIssue>",
        effects: 4,
    },
    Operation {
        code: 449,
        name: "stop serving",
        parameters: &[("on", "Rava.HttpServer.HttpListener")],
        result: "Outcome<Unit,Rava.HttpServer.ServerIssue>",
        effects: 4,
    },
    Operation {
        code: 450,
        name: "routes",
        parameters: &[("from", "List<Rava.HttpServer.Route<N>>")],
        result: "Outcome<Rava.HttpServer.RouteTable<N>,Rava.HttpServer.ServerIssue>",
        effects: 0,
    },
    Operation {
        code: 451,
        name: "route",
        parameters: &[
            ("of", "Rava.HttpServer.Request"),
            ("in", "Rava.HttpServer.RouteTable<N>"),
        ],
        result: "Outcome<Rava.HttpServer.Routed<N>,Rava.HttpServer.ServerIssue>",
        effects: 0,
    },
    Operation {
        code: 452,
        name: "text response",
        parameters: &[("content", "String"), ("status", "Nat")],
        result: "Rava.HttpServer.Response",
        effects: 0,
    },
    Operation {
        code: 453,
        name: "bytes response",
        parameters: &[("content", "Bytes"), ("status", "Nat"), ("media", "String")],
        result: "Outcome<Rava.HttpServer.Response,Rava.HttpServer.ServerIssue>",
        effects: 0,
    },
    Operation {
        code: 454,
        name: "empty response",
        parameters: &[("status", "Nat")],
        result: "Rava.HttpServer.Response",
        effects: 0,
    },
    Operation {
        code: 455,
        name: "header values",
        parameters: &[
            ("named", "Rava.Http.HeaderName"),
            ("in", "Rava.HttpServer.Request"),
        ],
        result: "List<Bytes>",
        effects: 0,
    },
    Operation {
        code: 456,
        name: "query values",
        parameters: &[("named", "String"), ("in", "Rava.HttpServer.Request")],
        result: "List<String>",
        effects: 0,
    },
    Operation {
        code: 457,
        name: "text body",
        parameters: &[("of", "Rava.HttpServer.Request")],
        result: "Outcome<String,Rava.HttpServer.ServerIssue>",
        effects: 0,
    },
    Operation {
        code: 458,
        name: "request stopped",
        parameters: &[("context", "Rava.HttpServer.RequestContext")],
        result: "Bool",
        effects: 4,
    },
    Operation {
        code: 464,
        name: "request id",
        parameters: &[("of", "Rava.HttpServer.Request")],
        result: "Nat",
        effects: 0,
    },
    Operation {
        code: 465,
        name: "request remaining",
        parameters: &[("context", "Rava.HttpServer.RequestContext")],
        result: "Duration",
        effects: 4,
    },
    Operation {
        code: 466,
        name: "narrow listener to addresses",
        parameters: &[
            ("addresses", "List<String>"),
            ("from", "Rava.HttpServer.HttpListener"),
        ],
        result: "Outcome<Rava.HttpServer.HttpListener,Rava.HttpServer.ServerIssue>",
        effects: 4,
    },
    Operation {
        code: 467,
        name: "narrow listener to peers",
        parameters: &[
            ("peers", "List<String>"),
            ("from", "Rava.HttpServer.HttpListener"),
        ],
        result: "Outcome<Rava.HttpServer.HttpListener,Rava.HttpServer.ServerIssue>",
        effects: 4,
    },
    Operation {
        code: 468,
        name: "limit listener",
        parameters: &[
            ("limit", "Rava.HttpServer.ServerLimit"),
            ("to", "Nat"),
            ("from", "Rava.HttpServer.HttpListener"),
        ],
        result: "Outcome<Rava.HttpServer.HttpListener,Rava.HttpServer.ServerIssue>",
        effects: 4,
    },
];
pub fn is_operation(code: u32) -> bool {
    (445..=458).contains(&code) || (464..=468).contains(&code)
}
pub fn validate_operation<S: Schema>(
    schema: &S,
    code: u32,
    args: &[u32],
    out: u32,
) -> Result<(), VerificationError> {
    let op = OPERATIONS
        .iter()
        .find(|op| op.code == code)
        .ok_or_else(|| crate::err(crate::verification::Check::UnknownCollectionOperation))?;
    crate::standard::validate_operation_patterns(schema, op, args, out)
}

pub fn validate_serve<S: Schema>(
    schema: &S,
    args: &[u32],
    out: u32,
    closure: u32,
    request: u32,
    context: u32,
    response: u32,
) -> Result<(), VerificationError> {
    if args.len() != 3 || schema.role(closure) != 5 || args[2] != closure || args[1] != context {
        return Err(crate::err(
            crate::verification::Check::InvalidTaskOperationDimensions,
        ));
    }
    crate::standard::validate_operation_patterns(schema, &SERVE, args, out)?;
    for (pattern, kind) in [
        ("Rava.HttpServer.Request", request),
        ("Rava.HttpServer.Response", response),
    ] {
        crate::standard::validate_pattern(
            schema,
            &crate::resources::Pattern::parse(pattern),
            kind,
        )?;
    }
    Ok(())
}
