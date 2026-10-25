//! HTTP client operations: one attempt per call under an HTTP grant, response and upload
//! bodies through the shared readers and writers, and narrowing of the grant.
use crate::resources::{Operation, Pattern, Schema};
use crate::verification::Check as V;
use crate::{VerificationError, err};

/// The role of `Rava.HttpClient.HttpGrant`, a carrier of its grant's number.
pub const HTTP_GRANT_ROLE: u8 = 58;

const NETWORK: u16 = 4;
#[cfg(test)]
const FAILURE: &str = "Rava.Failure.Failure<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpContext>";

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "send request",
        code: 403,
        parameters: &[
            ("request", "Rava.HttpClient.Request"),
            ("using", "Rava.HttpClient.HttpGrant"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.HttpClient.Response,Rava.Failure.Failure<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpContext>>",
        effects: NETWORK,
    },
    Operation {
        name: "open response",
        code: 404,
        parameters: &[
            ("request", "Rava.HttpClient.Request"),
            ("using", "Rava.HttpClient.HttpGrant"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.HttpClient.StreamedResponse,Rava.Failure.Failure<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpContext>>",
        effects: NETWORK,
    },
    Operation {
        name: "open upload",
        code: 405,
        parameters: &[
            ("request", "Rava.HttpClient.Request"),
            ("length", "Option<Nat>"),
            ("using", "Rava.HttpClient.HttpGrant"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.HttpClient.Upload,Rava.Failure.Failure<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpContext>>",
        effects: NETWORK,
    },
    Operation {
        name: "finish upload",
        code: 406,
        parameters: &[
            ("upload", "Rava.HttpClient.Upload"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.HttpClient.StreamedResponse,Rava.Failure.Failure<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpContext>>",
        effects: NETWORK,
    },
    Operation {
        name: "redirect target",
        code: 407,
        parameters: &[
            ("status", "Nat"),
            ("headers", "List<Rava.HttpClient.ReceivedHeader>"),
            ("from", "Rava.Url.Url"),
        ],
        result: "Option<Rava.Url.Url>",
        effects: 0,
    },
    Operation {
        name: "read from response",
        code: 408,
        parameters: &[
            (
                "from",
                "Rava.IO.Reader<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpIssue>",
            ),
            ("maximum", "Nat"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Option<Bytes>,Rava.IO.ReadFailure<Rava.HttpClient.HttpIssue>>",
        effects: NETWORK,
    },
    Operation {
        name: "close response reader",
        code: 409,
        parameters: &[(
            "reader",
            "Rava.IO.Reader<Rava.HttpClient.HttpIssue,Rava.HttpClient.HttpIssue>",
        )],
        result: "Outcome<Unit,Rava.IO.CloseFailure<Rava.HttpClient.HttpIssue>>",
        effects: NETWORK,
    },
    Operation {
        name: "write to upload",
        code: 410,
        parameters: &[
            ("content", "Bytes"),
            (
                "to",
                "Rava.IO.Writer<Rava.HttpClient.HttpIssue,Rava.HttpClient.UploadReceipt,Rava.HttpClient.HttpIssue>",
            ),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.IO.WriteProgress,Rava.IO.WriteFailure<Rava.HttpClient.HttpIssue>>",
        effects: NETWORK,
    },
    Operation {
        name: "flush upload",
        code: 411,
        parameters: &[
            (
                "writer",
                "Rava.IO.Writer<Rava.HttpClient.HttpIssue,Rava.HttpClient.UploadReceipt,Rava.HttpClient.HttpIssue>",
            ),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.HttpClient.UploadReceipt,Rava.IO.FlushFailure<Rava.HttpClient.HttpIssue,Rava.HttpClient.UploadReceipt>>",
        effects: NETWORK,
    },
    Operation {
        name: "abandon upload",
        code: 412,
        parameters: &[("upload", "Rava.HttpClient.Upload")],
        result: "Outcome<Unit,Rava.IO.CloseFailure<Rava.HttpClient.HttpIssue>>",
        effects: NETWORK,
    },
    Operation {
        name: "narrow http to origins",
        code: 413,
        parameters: &[
            ("origins", "List<Rava.Url.Url>"),
            ("from", "Rava.HttpClient.HttpGrant"),
        ],
        result: "Outcome<Rava.HttpClient.HttpGrant,Rava.HttpClient.HttpIssue>",
        effects: NETWORK,
    },
    Operation {
        name: "narrow http to paths",
        code: 414,
        parameters: &[
            ("prefixes", "List<String>"),
            ("from", "Rava.HttpClient.HttpGrant"),
        ],
        result: "Outcome<Rava.HttpClient.HttpGrant,Rava.HttpClient.HttpIssue>",
        effects: NETWORK,
    },
    Operation {
        name: "restrict http",
        code: 415,
        parameters: &[
            ("methods", "List<Rava.HttpClient.Method>"),
            ("actions", "List<Rava.HttpClient.HttpAction>"),
            ("from", "Rava.HttpClient.HttpGrant"),
        ],
        result: "Outcome<Rava.HttpClient.HttpGrant,Rava.HttpClient.HttpIssue>",
        effects: NETWORK,
    },
    Operation {
        name: "limit http uploads",
        code: 416,
        parameters: &[("to", "Nat"), ("from", "Rava.HttpClient.HttpGrant")],
        result: "Outcome<Rava.HttpClient.HttpGrant,Rava.HttpClient.HttpIssue>",
        effects: NETWORK,
    },
    Operation {
        name: "limit http downloads",
        code: 417,
        parameters: &[("to", "Nat"), ("from", "Rava.HttpClient.HttpGrant")],
        result: "Outcome<Rava.HttpClient.HttpGrant,Rava.HttpClient.HttpIssue>",
        effects: NETWORK,
    },
    Operation {
        code: 459,
        name: "cookie jar",
        parameters: &[("limits", "Rava.HttpClient.CookieLimits")],
        result: "Outcome<Rava.HttpClient.CookieJar,Rava.HttpClient.CookieJarIssue>",
        effects: 0,
    },
    Operation {
        code: 460,
        name: "cookie jar bytes",
        parameters: &[("of", "Rava.HttpClient.CookieJar")],
        result: "Bytes",
        effects: 0,
    },
    Operation {
        code: 461,
        name: "read cookie jar",
        parameters: &[("from", "Bytes")],
        result: "Outcome<Rava.HttpClient.CookieJar,Rava.HttpClient.CookieJarIssue>",
        effects: 0,
    },
    Operation {
        code: 462,
        name: "merge cookie jars",
        parameters: &[
            ("left", "Rava.HttpClient.CookieJar"),
            ("right", "Rava.HttpClient.CookieJar"),
        ],
        result: "Rava.HttpClient.CookieJar",
        effects: 0,
    },
    Operation {
        code: 463,
        name: "send exchange",
        parameters: &[
            ("request", "Rava.HttpClient.Request"),
            ("options", "Rava.HttpClient.ExchangeOptions"),
            ("using", "Rava.HttpClient.HttpGrant"),
            ("wait", "Rava.IO.Wait"),
        ],
        result: "Outcome<Rava.HttpClient.Exchange,Rava.Failure.Failure<Rava.HttpClient.ExchangeIssue,Rava.HttpClient.Exchange>>",
        effects: 4,
    },
];

pub fn is_operation(code: u32) -> bool {
    (403..=417).contains(&code) || (459..=463).contains(&code)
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

#[cfg(test)]
mod tests {
    #[test]
    fn every_failure_result_names_the_http_failure() {
        for operation in super::OPERATIONS {
            if operation.result.contains("Failure.Failure") {
                assert!(
                    operation.result.contains(super::FAILURE) || operation.code == 463,
                    "{}",
                    operation.name
                );
            }
        }
    }
}
