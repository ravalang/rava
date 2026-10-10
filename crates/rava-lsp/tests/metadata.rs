use rava_lsp::Server;
use rava_tooling::workspace::uri_from_path;
use serde_json::{Value, json};
fn request(server: &mut Server, method: &str, params: Value) -> Value {
    server
        .handle(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
        .remove(0)
}
#[test]
fn metadata_notifications_are_independent_clear_after_edits_and_supply_hover_prose() {
    let mut server = Server::default();
    let initialized = request(&mut server, "initialize", json!({}));
    assert_eq!(initialized["result"]["capabilities"]["hoverProvider"], true);
    assert!(
        initialized["result"]["capabilities"]
            .get("ravaMetadata")
            .is_none()
    );
    let uri = uri_from_path(
        &std::env::temp_dir().join(format!("rava-lsp-metadata-{}.rava", std::process::id())),
    )
    .unwrap();
    let text = "## @rava 9\npublic def answer() ret Int =\n  return 42\n";
    let messages=server.handle(&json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"text":text}}}));
    let published = messages
        .iter()
        .find(|m| m["method"] == "textDocument/publishDiagnostics")
        .unwrap();
    assert_eq!(
        published["params"]["diagnostics"][0]["source"],
        "rava-metadata"
    );
    assert_eq!(published["params"]["diagnostics"][0]["code"], "E_METADATA");
    let text = "## @rava 1\n## Original é 😀 documentation.\npublic def answer() ret Int =\n  return 42\ndef main() ret Int =\n  return call answer()\n";
    let messages=server.handle(&json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":text}]}}));
    assert!(
        messages
            .iter()
            .any(|m| m["method"] == "textDocument/publishDiagnostics"
                && m["params"]["uri"] == uri
                && m["params"]["diagnostics"] == json!([]))
    );
    let hover = request(
        &mut server,
        "textDocument/hover",
        json!({"textDocument":{"uri":uri},"position":{"line":5,"character":15}}),
    );
    assert!(
        hover["result"]["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Original é 😀 documentation.")
    );
    assert_eq!(hover["result"]["contents"]["kind"], "plaintext");
}

#[test]
fn real_stdio_metadata_diagnostics_and_hover_share_the_retained_revision() {
    use std::{
        io::BufReader,
        process::{Child, Command, Stdio},
        sync::mpsc,
        time::Duration,
    };
    struct Worker(Child);
    impl Drop for Worker {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut worker = Worker(
        Command::new(env!("CARGO_BIN_EXE_rava-lsp"))
            .env_remove("RAVA_STANDARD_LIBRARY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut input = worker.0.stdin.take().unwrap();
    let mut output = BufReader::new(worker.0.stdout.take().unwrap());
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut values = Vec::new();
        while let Some(frame) = rava_lsp::read_frame(&mut output).unwrap() {
            values.push(serde_json::from_slice::<Value>(&frame).unwrap());
        }
        let _ = send.send(values);
    });
    let uri = uri_from_path(&std::env::temp_dir().join(format!(
        "rava-lsp-metadata-stdio-{}.rava",
        std::process::id()
    )))
    .unwrap();
    let invalid = "## @rava 2\npublic def answer() ret Int =\n  return 42\n";
    let valid = "## @rava 1\n## Revised é 😀 prose.\npublic def answer() ret Int =\n  return 42\ndef main() ret Int =\n  return call answer()\n";
    for message in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"text":invalid}}}),
        json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":valid}]}}),
        json!({"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":uri},"position":{"line":5,"character":15}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"shutdown","params":null}),
        json!({"jsonrpc":"2.0","method":"exit"}),
    ] {
        rava_lsp::write_message(&mut input, &message).unwrap();
    }
    drop(input);
    let values = receive
        .recv_timeout(Duration::from_secs(60))
        .expect("owned LSP session completed");
    reader.join().unwrap();
    assert!(worker.0.wait().unwrap().success());
    let diagnostics = values
        .iter()
        .filter(|v| v["method"] == "textDocument/publishDiagnostics")
        .collect::<Vec<_>>();
    assert_eq!(diagnostics.len(), 2);
    assert_eq!(
        diagnostics[0]["params"]["diagnostics"][0]["source"],
        "rava-metadata"
    );
    assert_eq!(
        diagnostics[0]["params"]["diagnostics"][0]["code"],
        "E_METADATA"
    );
    assert_eq!(diagnostics[1]["params"]["diagnostics"], json!([]));
    let hover = values.iter().find(|v| v["id"] == 2).unwrap();
    assert!(
        hover["result"]["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Revised é 😀 prose.")
    );
}
