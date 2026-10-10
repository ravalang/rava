use rava_lsp::{Server, read_frame, write_message};
use serde_json::{Value, json};
use std::io::{Cursor, Write};
fn request(id: i64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}
#[test]
fn initialize_lifecycle_and_parameter_contract() {
    let mut s = Server::default();
    assert_eq!(
        s.handle(&request(1, "textDocument/hover", json!({})))[0]["error"]["code"],
        -32002
    );
    let result = s.handle(&request(2, "initialize", json!({})));
    let caps = &result[0]["result"]["capabilities"];
    assert_eq!(caps["textDocumentSync"]["change"], 1);
    assert_eq!(caps["positionEncoding"], "utf-16");
    assert_eq!(caps["completionProvider"]["resolveProvider"], false);
    assert_eq!(caps["documentHighlightProvider"], true);
    assert_eq!(
        s.handle(&request(3, "initialize", json!({})))[0]["error"]["code"],
        -32600
    );
    assert_eq!(
        s.handle(&request(4, "textDocument/hover", json!({})))[0]["error"]["code"],
        -32602
    );
    assert_eq!(
        s.handle(&request(5, "unknown", json!({})))[0]["error"]["code"],
        -32601
    );
    assert!(s.handle(&request(6, "shutdown", Value::Null))[0]["result"].is_null());
    assert_eq!(
        s.handle(&request(7, "textDocument/hover", json!({})))[0]["error"]["code"],
        -32600
    );
}
#[test]
fn live_diagnostics_clear_and_stale_change_is_ignored() {
    let mut s = Server::default();
    s.handle(&request(1, "initialize", json!({})));
    let uri = format!("file:///tmp/rava-lsp-{}.rava", std::process::id());
    let open = json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"text":"def main() ret Int =\n  return false\n"}}});
    let replies = s.handle(&open);
    assert!(
        replies
            .iter()
            .any(|r| r["params"]["diagnostics"][0]["code"] == "E_TYPE")
    );
    let change = json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"def main() ret Int =\n  return 42\n"}]}});
    let replies = s.handle(&change);
    assert!(
        replies
            .iter()
            .any(|r| r["params"]["diagnostics"] == json!([]) && r["params"]["version"] == 2)
    );
    let replies = s.handle(&change);
    assert_eq!(replies[0]["method"], "window/logMessage");
    let mut incremental = change;
    incremental["params"]["textDocument"]["version"] = json!(3);
    incremental["params"]["contentChanges"][0]["range"] = json!({});
    assert_eq!(s.handle(&incremental)[0]["method"], "window/logMessage");
}
#[test]
fn framing_bounds_and_truncation() {
    for bytes in [
        b"Content-Length: 16777217\r\n\r\n".to_vec(),
        b"Content-Length: 1\r\nContent-Length: 1\r\n\r\nX".to_vec(),
        b"Content-Length: x\r\n\r\n".to_vec(),
        b"Content-Length: 4\r\n\r\n{}".to_vec(),
        vec![b'a'; 9000],
    ] {
        assert!(read_frame(&mut Cursor::new(bytes)).is_err());
    }
    let value = json!({"text":"é😀"});
    let mut bytes = Vec::new();
    write_message(&mut bytes, &value).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&read_frame(&mut Cursor::new(bytes)).unwrap().unwrap())
            .unwrap(),
        value
    );
}
#[test]
fn real_stdio_binary_recovers_malformed_json_and_exits_cleanly() {
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_rava-lsp"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(b"Content-Length: 1\r\n\r\n{").unwrap();
    write_message(&mut input, &request(1, "initialize", json!({}))).unwrap();
    write_message(&mut input, &request(2, "shutdown", Value::Null)).unwrap();
    write_message(&mut input, &json!({"jsonrpc":"2.0","method":"exit"})).unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let mut frames = Cursor::new(output.stdout);
    let mut replies = Vec::new();
    while let Some(frame) = read_frame(&mut frames).unwrap() {
        replies.push(serde_json::from_slice::<Value>(&frame).unwrap());
    }
    assert_eq!(replies.len(), 3);
    assert_eq!(replies[0]["error"]["code"], -32700);
    assert_eq!(replies[1]["id"], 1);
    assert_eq!(replies[2]["id"], 2);
}

#[test]
fn all_editor_features_round_trip_through_the_stdio_binary() {
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_rava-lsp"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let uri = format!("file:///tmp/rava-lsp-wire-{}.rava", std::process::id());
    let text = "def combine(first x of Int, second y of Int) ret Int =\n  return x+y\ndef main() ret Int =\n  let inferred be call combine(first: 1, second: 2)\n  return inferred\n";
    let pos = |needle: &str| {
        let byte = text.find(needle).unwrap();
        let prefix = &text[..byte];
        json!({"line":prefix.bytes().filter(|b|*b==b'\n').count(),"character":prefix.rsplit('\n').next().unwrap().encode_utf16().count()})
    };
    write_message(
        &mut input,
        &request(
            1,
            "initialize",
            json!({"initializationOptions":{"inlayHints":true}}),
        ),
    )
    .unwrap();
    write_message(
        &mut input,
        &json!({"jsonrpc":"2.0","method":"initialized","params":{}}),
    )
    .unwrap();
    write_message(&mut input,&json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"text":text}}})).unwrap();
    let range = json!({"start":{"line":0,"character":0},"end":{"line":10,"character":0}});
    for (id, method, position) in [
        (2, "hover", pos("combine(first: 1")),
        (3, "definition", pos("combine(first: 1")),
        (4, "completion", pos("inferred\n")),
        (5, "signatureHelp", pos("2)")),
        (6, "documentSymbol", Value::Null),
        (7, "semanticTokens/full", Value::Null),
        (8, "inlayHint", Value::Null),
        (9, "formatting", Value::Null),
        (10, "codeAction", Value::Null),
        (12, "documentHighlight", pos("first: 1")),
    ] {
        write_message(&mut input,&request(id,&format!("textDocument/{method}"),json!({"textDocument":{"uri":uri},"position":position,"range":range,"options":{"tabSize":2,"insertSpaces":true},"context":{"diagnostics":[]}}))).unwrap();
    }
    let broken = text.replace("return inferred", "return true");
    for (version, text) in [(2, broken.as_str()), (3, text)] {
        write_message(&mut input,&json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":text}]}})).unwrap();
        write_message(
            &mut input,
            &request(
                11 + version,
                "textDocument/documentHighlight",
                json!({"textDocument":{"uri":uri},"position":{"line":0,"character":19}}),
            ),
        )
        .unwrap();
    }
    write_message(&mut input, &request(11, "shutdown", Value::Null)).unwrap();
    write_message(&mut input, &json!({"jsonrpc":"2.0","method":"exit"})).unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut frames = Cursor::new(output.stdout);
    let mut replies = std::collections::BTreeMap::new();
    let mut notices = Vec::new();
    while let Some(frame) = read_frame(&mut frames).unwrap() {
        let v: Value = serde_json::from_slice(&frame).unwrap();
        if let Some(id) = v["id"].as_i64() {
            assert!(v.get("error").is_none(), "{v:?}");
            replies.insert(id, v["result"].clone());
        } else {
            notices.push(v);
        }
    }
    assert!(
        replies[&2]["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("combine")
    );
    assert_eq!(replies[&3]["uri"], uri);
    assert!(!replies[&4]["items"].as_array().unwrap().is_empty());
    assert_eq!(replies[&5]["activeParameter"], 1);
    assert_eq!(replies[&6].as_array().unwrap().len(), 2);
    assert!(!replies[&7]["data"].as_array().unwrap().is_empty());
    assert!(
        replies[&8]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["label"] == ": Int")
    );
    assert!(
        replies[&9][0]["newText"]
            .as_str()
            .unwrap()
            .contains("x + y")
    );
    assert_eq!(replies[&10][0]["kind"], "source.format");
    assert_eq!(replies[&12].as_array().unwrap().len(), 4);
    assert_eq!(replies[&13], json!([]));
    assert_eq!(replies[&14], replies[&12]);
    assert!(
        notices
            .iter()
            .any(|n| n["params"]["version"] == 2
                && n["params"]["diagnostics"][0]["code"] == "E_TYPE")
    );
    assert!(
        notices
            .iter()
            .any(|n| n["params"]["version"] == 3 && n["params"]["diagnostics"] == json!([]))
    );
}

#[test]
fn queued_cancellation_discards_the_computed_response() {
    use std::io::{self, BufRead, Read};
    struct Input {
        bytes: Cursor<Vec<u8>>,
        done: Option<std::sync::mpsc::Sender<()>>,
    }
    impl Read for Input {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            self.bytes.read(b)
        }
    }
    impl BufRead for Input {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            if self.bytes.position() == self.bytes.get_ref().len() as u64
                && let Some(done) = self.done.take()
            {
                let _ = done.send(());
            }
            self.bytes.fill_buf()
        }
        fn consume(&mut self, n: usize) {
            self.bytes.consume(n);
        }
    }
    struct Output {
        bytes: Vec<u8>,
        wait: Option<std::sync::mpsc::Receiver<()>>,
    }
    impl Write for Output {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if let Some(wait) = self.wait.take() {
                wait.recv_timeout(std::time::Duration::from_secs(3))
                    .map_err(io::Error::other)?;
            }
            self.bytes.write(b)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let uri = format!("file:///tmp/rava-lsp-cancel-{}.rava", std::process::id());
    let mut bytes = Vec::new();
    for message in [
        request(1, "initialize", json!({})),
        json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"text":"def main() ret Int =\n  return 42\n"}}}),
        request(
            2,
            "textDocument/documentHighlight",
            json!({"textDocument":{"uri":uri},"position":{"line":0,"character":5}}),
        ),
        json!({"jsonrpc":"2.0","method":"$/cancelRequest","params":{"id":2}}),
        request(3, "shutdown", Value::Null),
        json!({"jsonrpc":"2.0","method":"exit"}),
    ] {
        write_message(&mut bytes, &message).unwrap();
    }
    let (send, receive) = std::sync::mpsc::channel();
    let mut output = Output {
        bytes: Vec::new(),
        wait: Some(receive),
    };
    assert_eq!(
        rava_lsp::serve(
            Input {
                bytes: Cursor::new(bytes),
                done: Some(send)
            },
            &mut output
        )
        .unwrap(),
        0
    );
    let mut frames = Cursor::new(output.bytes);
    let mut cancelled = false;
    while let Some(frame) = read_frame(&mut frames).unwrap() {
        let reply: Value = serde_json::from_slice(&frame).unwrap();
        if reply["id"] == 2 {
            assert_eq!(reply["error"]["code"], -32800);
            assert!(reply.get("result").is_none());
            cancelled = true;
        }
    }
    assert!(cancelled);
}

#[test]
fn receiver_effect_and_label_context_follow_the_current_document() {
    let mut server = Server::default();
    server.handle(&request(1, "initialize", json!({})));
    let uri = format!("file:///tmp/rava-lsp-context-{}.rava", std::process::id());
    let first = "type Sale has\r\n  amount of Int\r\ndef inspect(sale of Sale) ret Int =\r\n  let note be \"😀\"\r\n  return sale.am\r\n";
    server.handle(&json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"text":first}}}));
    let result = server.handle(&request(
        2,
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":{"line":4,"character":16}}),
    ));
    let completion = &result[0]["result"];
    let fields = completion
        .as_array()
        .or_else(|| completion["items"].as_array())
        .unwrap();
    let amount = fields.iter().find(|i| i["label"] == "amount").unwrap();
    assert_eq!(amount["detail"], "Int");
    assert_eq!(
        amount["textEdit"]["range"],
        json!({"start":{"line":4,"character":14},"end":{"line":4,"character":16}})
    );

    let second = "def earlier() ret Unit requires [Network] =\n  return ()\ndef later() ret Unit requires [Console, \n";
    server.handle(&json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":second}]}}));
    let result = server.handle(&request(3, "textDocument/completion", json!({"textDocument":{"uri":uri},"position":{"line":2,"character":second.lines().last().unwrap().len()}})));
    let completion = &result[0]["result"];
    let effects = completion
        .as_array()
        .or_else(|| completion["items"].as_array())
        .unwrap();
    assert!(effects.iter().any(|i| i["label"] == "Network"));
    assert!(
        !effects
            .iter()
            .any(|i| i["label"] == "Console" || i["label"] == "amount")
    );

    let third = "def combine(first x of Int, second y of Int) ret Int =\n  return x + y\ndef main() ret Int =\n  return call combine(second: 2, \n";
    let position = json!({"line":3,"character":third.lines().last().unwrap().len()});
    server.handle(&json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":3},"contentChanges":[{"text":third}]}}));
    let result = server.handle(&request(
        4,
        "textDocument/completion",
        json!({"textDocument":{"uri":uri},"position":position}),
    ));
    let completion = &result[0]["result"];
    let labels = completion
        .as_array()
        .or_else(|| completion["items"].as_array())
        .unwrap();
    assert!(
        labels
            .iter()
            .any(|i| i["label"] == "first" && i["textEdit"]["newText"] == "first: ")
    );
    assert!(!labels.iter().any(|i| i["label"] == "second"));
    let result = server.handle(&request(
        5,
        "textDocument/signatureHelp",
        json!({"textDocument":{"uri":uri},"position":position}),
    ));
    assert_eq!(result[0]["result"]["activeParameter"], 0);
}
