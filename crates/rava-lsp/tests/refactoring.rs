use rava_lsp::{Server, read_frame, write_message};
use rava_tooling::workspace::{Position, ToolingWorkspace, byte_offset, uri_from_path};
use serde_json::{Value, json};
use std::io::{Cursor, Write};
fn request(id: i64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}
fn at(text: &str, needle: &str) -> Value {
    let prefix = &text[..text.find(needle).unwrap()];
    json!({"line":prefix.bytes().filter(|b|*b==b'\n').count(),"character":prefix.rsplit('\n').next().unwrap().encode_utf16().count()})
}
#[test]
fn reference_and_rename_capabilities_validate_request_parameters() {
    let mut s = Server::default();
    let initialize = s.handle(&request(1, "initialize", json!({})));
    assert_eq!(
        initialize[0]["result"]["capabilities"]["referencesProvider"],
        true
    );
    assert_eq!(
        initialize[0]["result"]["capabilities"]["renameProvider"]["prepareProvider"],
        true
    );
    let text = "def main() ret Int =\n  let value be 1\n  return value\n";
    let uri = format!(
        "file:///tmp/rava-rename-protocol-{}.rava",
        std::process::id()
    );
    s.handle(&json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":4,"text":text}}}));
    for (id, method, extra) in [
        (2, "textDocument/references", json!({})),
        (3, "textDocument/rename", json!({"newName":7})),
    ] {
        let mut params = json!({"textDocument":{"uri":uri},"position":at(text,"value be")});
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert_eq!(
            s.handle(&request(id, method, params))[0]["error"]["code"],
            -32602
        );
    }
    let error = s.handle(&request(
        4,
        "textDocument/rename",
        json!({"textDocument":{"uri":uri},"position":at(text,"value be"),"newName":"two\nlines"}),
    ));
    assert_eq!(error[0]["error"]["code"], -32803);
    assert!(error[0]["error"]["data"]["diagnostics"].is_array());
}
#[test]
fn real_stdio_references_prepare_and_rename_apply_to_a_checked_fresh_workspace() {
    let text = "closed type Day has\n  ordinal of Int\n  supports order using function day key\ndef day key(from day of Day) ret Int =\n  return day's ordinal\ndef main() ret Bool =\n  let first be Day {ordinal: 1}\n  let second be Day {ordinal: 2}\n  return first == second\n";
    let path = std::env::temp_dir().join(format!("rava-rename-wire-{}.rava", std::process::id()));
    std::fs::write(&path, text).unwrap();
    let uri = uri_from_path(&path).unwrap();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_rava-lsp"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    write_message(&mut input, &request(1, "initialize", json!({}))).unwrap();
    write_message(&mut input,&json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":12,"text":text}}})).unwrap();
    write_message(&mut input,&request(2,"textDocument/references",json!({"textDocument":{"uri":uri},"position":at(text,"day key"),"context":{"includeDeclaration":true}}))).unwrap();
    write_message(
        &mut input,
        &request(
            3,
            "textDocument/prepareRename",
            json!({"textDocument":{"uri":uri},"position":at(text,"day key")}),
        ),
    )
    .unwrap();
    write_message(&mut input,&request(4,"textDocument/rename",json!({"textDocument":{"uri":uri},"position":at(text,"day key"),"newName":"ordinal key"}))).unwrap();
    write_message(&mut input, &request(5, "shutdown", Value::Null)).unwrap();
    write_message(&mut input, &json!({"jsonrpc":"2.0","method":"exit"})).unwrap();
    input.flush().unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut stream = Cursor::new(output.stdout);
    let mut replies = std::collections::BTreeMap::new();
    while let Some(frame) = read_frame(&mut stream).unwrap() {
        let v: Value = serde_json::from_slice(&frame).unwrap();
        if let Some(id) = v["id"].as_i64() {
            replies.insert(id, v);
        }
    }
    assert_eq!(
        replies[&2]["result"].as_array().unwrap().len(),
        2,
        "{:?}",
        replies
    );
    assert_eq!(replies[&3]["result"]["placeholder"], "day key");
    let change = &replies[&4]["result"]["documentChanges"][0];
    assert_eq!(change["textDocument"]["version"], 12, "{:?}", replies);
    let mut workspace = ToolingWorkspace::default();
    workspace.open(&uri, 12, text).unwrap();
    let source = workspace.source(&uri).unwrap();
    let mut revised = text.to_owned();
    for edit in change["edits"].as_array().unwrap().iter().rev() {
        let start = byte_offset(
            &source,
            Position::from_json(&edit["range"]["start"]).unwrap(),
        )
        .unwrap();
        let end =
            byte_offset(&source, Position::from_json(&edit["range"]["end"]).unwrap()).unwrap();
        revised.replace_range(start..end, edit["newText"].as_str().unwrap());
    }
    workspace.change(&uri, 13, &revised).unwrap();
    let analysis = workspace.analyze(&uri).unwrap();
    assert!(analysis.successful, "{:?}", analysis.diagnostics);
    assert_eq!(revised.matches("ordinal key").count(), 2);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    std::fs::remove_file(path).unwrap();
}
