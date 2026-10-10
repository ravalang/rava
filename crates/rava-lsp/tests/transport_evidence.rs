use rava_lsp::{read_frame, write_message};
use rava_source::diagnostic::{FactValue, Reason};
use serde_json::{Value, json};
use std::io::{self, Cursor, Write};
#[test]
fn malformed_frames_retain_the_specific_grammar_or_measured_failure() {
    for (bytes, reason) in [
        (
            b"Content-Length: 16777217\r\n\r\n".to_vec(),
            Reason::TransportLimit,
        ),
        (
            b"Content-Length: 1\r\nContent-Length: 1\r\n\r\nX".to_vec(),
            Reason::TransportSyntax,
        ),
        (
            b"Content-Length: x\r\n\r\n".to_vec(),
            Reason::TransportSyntax,
        ),
        (
            b"Content-Length: 4\r\n\r\n{}".to_vec(),
            Reason::TransportTruncated,
        ),
        (b"Content-Length: 4".to_vec(), Reason::TransportTruncated),
        (vec![b'a'; 9000], Reason::TransportLimit),
        (b"\r\n".to_vec(), Reason::TransportSyntax),
        (vec![255, b'\n'], Reason::TransportSyntax),
    ] {
        let error = read_frame(&mut Cursor::new(bytes)).unwrap_err();
        let d = rava_lsp::transport::diagnostic(&error);
        let e = d.explanation.unwrap();
        e.validate().unwrap();
        assert_eq!(e.reason, reason);
        assert!(d.labels.is_empty());
    }
    let error = read_frame(&mut Cursor::new(b"Content-Length: 4\r\n\r\n{}".to_vec())).unwrap_err();
    let d = rava_lsp::transport::diagnostic(&error);
    assert!(d.explanation.unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::Bounds { minimum: Some(expected), observed, .. } if expected == "4" && observed == "2")));
}
#[test]
fn output_io_keeps_flush_stage_and_escapes_foreign_control_text() {
    struct Output;
    impl Write for Output {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::other("receiver\x1b[2J unavailable"))
        }
    }
    let error = write_message(&mut Output, &json!({"ok":true})).unwrap_err();
    let d = rava_lsp::transport::diagnostic(&error);
    assert_eq!(d.explanation.as_ref().unwrap().reason, Reason::TransportIo);
    assert!(
        d.explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .any(|f| matches!(&f.value, FactValue::Operation(s) if s == "flush response"))
    );
    let text = rava_diagnostics::human(&d, &rava_diagnostics::Sources::default(), false);
    assert!(!text.contains('\x1b'));
    assert!(text.contains("\\u{1b}"));
}
#[test]
fn process_transport_failure_preserves_json_rpc_framing_and_shared_stderr() {
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_rava-lsp"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .env("NO_COLOR", "1")
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"Content-Length: 4\r\n\r\n{}")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let mut frames = Cursor::new(output.stdout);
    let reply: Value = serde_json::from_slice(&read_frame(&mut frames).unwrap().unwrap()).unwrap();
    assert_eq!(reply["error"]["code"], -32600);
    assert_eq!(
        reply["error"]["data"]["diagnostics"][0]["explanation"]["reason"],
        "tools.transport_truncated"
    );
    assert!(read_frame(&mut frames).unwrap().is_none());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("partway through the body"));
    assert!(!stderr.contains('\x1b'));
}
#[test]
fn workspace_and_request_failures_keep_typed_evidence_in_protocol_data() {
    let mut server = rava_lsp::Server::default();
    let error =
        server.handle(&json!({"jsonrpc":"2.0","id":1,"method":"textDocument/hover","params":{}}));
    assert_eq!(error[0]["error"]["code"], -32002);
    assert_eq!(
        error[0]["error"]["data"]["diagnostics"][0]["explanation"]["reason"],
        "tools.protocol_request"
    );
    server.handle(&json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{}}));
    let error = server.handle(&json!({"jsonrpc":"2.0","id":3,"method":"textDocument/hover","params":{"textDocument":{"uri":"https://example.com/file"}}}));
    assert_eq!(error[0]["error"]["code"], -32602);
    assert_eq!(
        error[0]["error"]["data"]["diagnostics"][0]["explanation"]["reason"],
        "tools.workspace_uri"
    );
}

#[test]
fn closing_before_shutdown_reports_the_session_requirement() {
    let error = rava_lsp::serve(Cursor::new(Vec::<u8>::new()), Vec::new()).unwrap_err();
    let d = rava_lsp::transport::diagnostic(&error);
    assert_eq!(
        d.explanation.as_ref().unwrap().reason,
        Reason::TransportState
    );
    d.explanation.unwrap().validate().unwrap();
}

#[test]
fn oversized_escaped_response_reports_exact_bytes_without_writing_a_frame() {
    let count = 16 * 1024 * 1024 / 6 + 1;
    let value = Value::String("\0".repeat(count));
    let mut output = Vec::new();
    let error = write_message(&mut output, &value).unwrap_err();
    assert!(output.is_empty());
    let d = rava_lsp::transport::diagnostic(&error);
    let e = d.explanation.unwrap();
    e.validate().unwrap();
    assert_eq!(e.reason, Reason::TransportLimit);
    assert!(
        e.facts
            .iter()
            .any(|f| matches!(&f.value, FactValue::Budget {
        maximum: Some(16777216), observed: Some(n), ..
    } if *n == (6 * count + 2) as u64))
    );
}
