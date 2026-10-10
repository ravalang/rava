//! Protocol status codes keep their standard meaning while carrying Rava evidence.
use rava_source::{
    Diagnostic,
    diagnostic::{Explanation, FactValue, Reason},
};
use rava_tooling::failure::WorkspaceError;
use serde_json::{Value, json};
#[derive(Clone, Copy, Debug)]
pub enum Problem {
    AlreadyInitialized,
    NotInitialized,
    Shutdown,
    Method,
    Parameters,
    Message,
    Json,
    Cancelled,
}
impl Problem {
    fn details(self) -> (i64, &'static str, &'static str, &'static str) {
        match self {
            Self::AlreadyInitialized => (
                -32600,
                "already_initialized",
                "The language server is already initialized.",
                "Send initialize once for each language-server process.",
            ),
            Self::NotInitialized => (
                -32002,
                "not_initialized",
                "The language server has not been initialized.",
                "Complete the initialize request before sending document requests.",
            ),
            Self::Shutdown => (
                -32600,
                "shut_down",
                "The language server has already shut down.",
                "Send exit, or start and initialize a new language-server process.",
            ),
            Self::Method => (
                -32601,
                "unsupported_method",
                "This language-server method is not supported.",
                "Use a method advertised by the initialize capabilities.",
            ),
            Self::Parameters => (
                -32602,
                "invalid_parameters",
                "The document request has invalid parameters.",
                "Supply a local file URI and, where required, a position inside the current document in UTF-16 units.",
            ),
            Self::Message => (
                -32600,
                "invalid_request",
                "The editor sent an invalid JSON-RPC request.",
                "Supply jsonrpc 2.0, a String method and an optional String, integer or null id.",
            ),
            Self::Json => (
                -32700,
                "invalid_json",
                "The editor sent a message that is not valid JSON.",
                "Send one complete JSON value in the framed message body.",
            ),
            Self::Cancelled => (
                -32800,
                "request_cancelled",
                "This editor request was cancelled.",
                "The cancelled result was discarded. A new request uses the current document revision.",
            ),
        }
    }
}
pub struct RequestError {
    pub code: i64,
    pub evidence: WorkspaceError,
}
impl RequestError {
    pub fn new(problem: Problem, operation: &str) -> Self {
        let (code, name, message, requirement) = problem.details();
        let mut e = Explanation::new(Reason::ProtocolRequest);
        e.fact(FactValue::Operation(operation.into()), None);
        e.fact(
            FactValue::Name {
                spelling: name.into(),
                namespace: "JSON-RPC problem".into(),
            },
            None,
        );
        e.fact(
            FactValue::Requirement {
                rule: "R069".into(),
                detail: requirement.into(),
            },
            None,
        );
        let mut d = Diagnostic::error("E_LSP_REQUEST", message).explained(e);
        d.rule = Some("R069");
        d.notes.push(requirement.into());
        Self {
            code,
            evidence: WorkspaceError::single(d),
        }
    }
    pub fn workspace(code: i64, evidence: WorkspaceError) -> Self {
        Self { code, evidence }
    }
    pub fn reply(self, id: Value) -> Value {
        json!({"jsonrpc":"2.0","id":id,"error":{"code":self.code,"message":self.evidence.to_string(),"data":{"diagnostics":self.evidence.json()}}})
    }
}
