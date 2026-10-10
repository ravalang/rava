//! Stdio framing retains the failing stage and measured byte counts.
use super::{MAX_HEADER, MAX_MESSAGE};
use rava_source::{
    Diagnostic,
    diagnostic::{Explanation, FactValue, Reason},
};
use serde_json::Value;
use std::io::{self, BufRead, Write};

#[derive(Debug)]
enum Problem {
    SessionEnd,
    Io {
        stage: &'static str,
        detail: String,
    },
    Syntax {
        expected: &'static str,
        found: &'static str,
    },
    Truncated {
        stage: &'static str,
        expected: Option<usize>,
        observed: usize,
    },
    Limit {
        resource: &'static str,
        maximum: usize,
        observed: usize,
    },
}
#[derive(Debug)]
struct FrameError(Problem);
impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Problem::SessionEnd => f.write_str("the editor connection ended before shutdown"),
            Problem::Io { stage, detail } => write!(f, "{stage}: {detail}"),
            Problem::Syntax { expected, found } => {
                write!(f, "LSP framing expected {expected}; received {found}")
            }
            Problem::Truncated {
                stage,
                expected,
                observed,
            } => write!(
                f,
                "truncated LSP {stage}: received {observed} bytes{}",
                expected.map_or(String::new(), |n| format!(" of {n}"))
            ),
            Problem::Limit {
                resource,
                maximum,
                observed,
            } => write!(
                f,
                "LSP {resource} exceeds its {maximum}-byte limit: {observed} bytes"
            ),
        }
    }
}
impl std::error::Error for FrameError {}
fn framing(problem: Problem) -> io::Error {
    let kind = if matches!(problem, Problem::Truncated { .. }) {
        io::ErrorKind::UnexpectedEof
    } else {
        io::ErrorKind::InvalidData
    };
    io::Error::new(kind, FrameError(problem))
}
pub(crate) fn operation(stage: &'static str, error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        FrameError(Problem::Io {
            stage,
            detail: error.to_string(),
        }),
    )
}
pub(crate) fn session_end() -> io::Error {
    io::Error::new(
        io::ErrorKind::UnexpectedEof,
        FrameError(Problem::SessionEnd),
    )
}
pub fn diagnostic(error: &io::Error) -> Diagnostic {
    let fallback = FrameError(Problem::Io {
        stage: "serve language-server stdio",
        detail: error.to_string(),
    });
    let failure = error
        .get_ref()
        .and_then(|e| e.downcast_ref::<FrameError>())
        .unwrap_or(&fallback);
    let reason = match failure.0 {
        Problem::SessionEnd => Reason::TransportState,
        Problem::Io { .. } => Reason::TransportIo,
        Problem::Syntax { .. } => Reason::TransportSyntax,
        Problem::Truncated { .. } => Reason::TransportTruncated,
        Problem::Limit { .. } => Reason::TransportLimit,
    };
    let mut e = Explanation::new(reason);
    let (operation, headline, guidance) = match &failure.0 {
        Problem::SessionEnd => {
            e.fact(FactValue::Requirement { rule: "R069".into(), detail: "The client must complete shutdown before ending the language-server session.".into() }, None);
            (
                "close editor session",
                "The editor connection ended before the language server shut down.".into(),
                "Complete the shutdown request before sending exit or closing the connection."
                    .into(),
            )
        }
        Problem::Io { stage, detail } => {
            e.fact(
                FactValue::External {
                    operation: (*stage).into(),
                    detail: detail.clone(),
                },
                None,
            );
            (
                *stage,
                format!("The language server could not {stage}."),
                format!("{detail}. Check the editor's connection to rava-lsp."),
            )
        }
        Problem::Syntax { expected, found } => {
            e.fact(
                FactValue::Syntax {
                    expected: vec![(*expected).into()],
                    found: (*found).into(),
                },
                None,
            );
            (
                "read message header",
                "The editor connection sent an invalid message header.".into(),
                format!("Expected {expected}; received {found}. Check the client's LSP framing."),
            )
        }
        Problem::Truncated {
            stage,
            expected,
            observed,
        } => {
            e.fact(
                FactValue::Bounds {
                    domain: format!("LSP {stage} bytes"),
                    minimum: expected.map(|n| n.to_string()),
                    maximum: expected.map(|n| n.to_string()),
                    observed: observed.to_string(),
                },
                None,
            );
            (
                *stage,
                format!("The editor connection ended partway through the {stage}."),
                "Reconnect the editor after its transport is available again.".into(),
            )
        }
        Problem::Limit {
            resource,
            maximum,
            observed,
        } => {
            e.fact(
                FactValue::Budget {
                    name: format!("LSP {resource} bytes"),
                    maximum: Some(*maximum as u64),
                    observed: Some(*observed as u64),
                },
                None,
            );
            (
                *resource,
                format!(
                    "The language-server {resource} needs {observed} bytes; the limit is {maximum}."
                ),
                "Reduce the document or response size within the supported protocol limit.".into(),
            )
        }
    };
    e.fact(FactValue::Operation(operation.into()), None);
    let mut d = Diagnostic::error("E_LSP_TRANSPORT", headline).explained(e);
    d.rule = Some("R069");
    d.notes.push(guidance);
    d
}
pub fn report(error: &io::Error) {
    let d = diagnostic(error);
    let _ = io::stderr().lock().write_all(
        rava_diagnostics::human(
            &d,
            &rava_diagnostics::Sources::default(),
            rava_diagnostics::Color::Auto.stderr(),
        )
        .as_bytes(),
    );
}

pub fn read_frame(input: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut size = None;
    let mut header_bytes = 0usize;
    loop {
        let mut line = Vec::new();
        loop {
            let available = input
                .fill_buf()
                .map_err(|e| operation("read message header", e))?;
            if available.is_empty() {
                if header_bytes == 0 && line.is_empty() {
                    return Ok(None);
                }
                return Err(framing(Problem::Truncated {
                    stage: "header",
                    expected: None,
                    observed: header_bytes,
                }));
            }
            let n = available
                .iter()
                .position(|b| *b == b'\n')
                .map_or(available.len(), |n| n + 1);
            header_bytes = header_bytes.saturating_add(n);
            if header_bytes > MAX_HEADER {
                return Err(framing(Problem::Limit {
                    resource: "header",
                    maximum: MAX_HEADER,
                    observed: header_bytes,
                }));
            }
            line.extend_from_slice(&available[..n]);
            input.consume(n);
            if line.ends_with(b"\n") {
                break;
            }
        }
        if line == b"\r\n" || line == b"\n" {
            break;
        }
        let line = std::str::from_utf8(&line).map_err(|_| {
            framing(Problem::Syntax {
                expected: "header text",
                found: "invalid UTF-8 bytes",
            })
        })?;
        let (key, value) = line.trim_end().split_once(':').ok_or_else(|| {
            framing(Problem::Syntax {
                expected: "a header name followed by a colon and value",
                found: "a line without a colon",
            })
        })?;
        if key.eq_ignore_ascii_case("Content-Length") {
            if size.is_some() {
                return Err(framing(Problem::Syntax {
                    expected: "one Content-Length header",
                    found: "a repeated Content-Length header",
                }));
            }
            let length = value.trim().parse::<usize>().map_err(|_| {
                framing(Problem::Syntax {
                    expected: "a nonnegative Content-Length within the platform's integer range",
                    found: "an invalid byte count",
                })
            })?;
            if length > MAX_MESSAGE {
                return Err(framing(Problem::Limit {
                    resource: "message body",
                    maximum: MAX_MESSAGE,
                    observed: length,
                }));
            }
            size = Some(length);
        }
    }
    let size = size.ok_or_else(|| {
        framing(Problem::Syntax {
            expected: "a Content-Length header",
            found: "no Content-Length header",
        })
    })?;
    let mut body = vec![0; size];
    let mut received = 0;
    while received < size {
        match input.read(&mut body[received..]) {
            Ok(0) => {
                return Err(framing(Problem::Truncated {
                    stage: "body",
                    expected: Some(size),
                    observed: received,
                }));
            }
            Ok(n) => received += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(operation("read message body", e)),
        }
    }
    Ok(Some(body))
}
/// Count the exact encoded demand while retaining at most the protocol budget.
/// An oversized response never writes a partial frame to the editor.
#[derive(Default)]
struct ResponseBuffer {
    bytes: Vec<u8>,
    observed: usize,
}
impl Write for ResponseBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.observed = self.observed.saturating_add(bytes.len());
        if self.observed <= MAX_MESSAGE {
            self.bytes.extend_from_slice(bytes);
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub fn write_message(output: &mut impl Write, message: &Value) -> io::Result<()> {
    let mut buffer = ResponseBuffer::default();
    serde_json::to_writer(&mut buffer, message)
        .map_err(|e| operation("encode response", io::Error::other(e)))?;
    if buffer.observed > MAX_MESSAGE {
        return Err(framing(Problem::Limit {
            resource: "response",
            maximum: MAX_MESSAGE,
            observed: buffer.observed,
        }));
    }
    let body = buffer.bytes;
    write!(output, "Content-Length: {}\r\n\r\n", body.len())
        .map_err(|e| operation("write response header", e))?;
    output
        .write_all(&body)
        .map_err(|e| operation("write response body", e))?;
    output.flush().map_err(|e| operation("flush response", e))
}
