use rava_lsp::{read_frame, write_message};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::Cursor,
    process::{Command, Stdio},
};

fn request(id: i64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}
fn position(source: &str, byte: usize) -> Value {
    let prefix = &source[..byte];
    json!({"line":prefix.bytes().filter(|b|*b==b'\n').count(),"character":prefix.rsplit('\n').next().unwrap().encode_utf16().count()})
}

#[test]
fn concept_services_use_the_same_facts_over_real_stdio() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rava-lsp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let uri = format!("file:///tmp/rava-concept-wire-{}.rava", std::process::id());
    let source = "closed type Day has\r\n  ordinal of Int\r\nfor Day\r\n  supports order using function day key\r\ndef day key(from day of Day) ret Int =\r\n  return day's ordinal\r\ndef main() ret Int =\r\n  let label be \"🌱\"\r\n  let day be Day {ordinal: 7}\r\n  return day.ordinal\r\n";
    write_message(&mut input, &request(1, "initialize", json!({}))).unwrap();
    write_message(&mut input,&json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"text":source}}})).unwrap();
    let key = source.find("function day key").unwrap() + "function ".len();
    for (id, method, at) in [
        (
            2,
            "hover",
            source.find("day of Day").unwrap() + "day of ".len(),
        ),
        (3, "definition", key),
        (
            4,
            "completion",
            source.rfind("day.ordinal").unwrap() + "day.or".len(),
        ),
        (5, "documentHighlight", key),
        (6, "documentSymbol", 0),
        (7, "hover", source.rfind("day.ordinal").unwrap()),
    ] {
        write_message(
            &mut input,
            &request(
                id,
                &format!("textDocument/{method}"),
                json!({"textDocument":{"uri":uri},"position":position(source,at)}),
            ),
        )
        .unwrap();
    }
    write_message(&mut input, &request(8, "shutdown", Value::Null)).unwrap();
    write_message(&mut input, &json!({"jsonrpc":"2.0","method":"exit"})).unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    let mut frames = Cursor::new(output.stdout);
    let mut replies = BTreeMap::new();
    while let Some(frame) = read_frame(&mut frames).unwrap() {
        let value: Value = serde_json::from_slice(&frame).unwrap();
        if let Some(id) = value["id"].as_i64() {
            replies.insert(id, value);
        }
    }
    for id in 1..=8 {
        assert!(replies.contains_key(&id), "missing {id}: {replies:?}");
    }
    assert!(
        replies[&2]["result"]["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Supports equality and order")
    );
    assert_eq!(replies[&3]["result"]["uri"], uri);
    let result = &replies[&4]["result"];
    let completion = result
        .as_array()
        .or_else(|| result["items"].as_array())
        .unwrap();
    assert_eq!(completion.len(), 1, "{completion:?}");
    assert_eq!(completion[0]["label"], "ordinal");
    assert_eq!(completion[0]["textEdit"]["range"]["start"]["line"], 9);
    assert_eq!(replies[&5]["result"].as_array().unwrap().len(), 2);
    let symbols = replies[&6]["result"].as_array().unwrap();
    let day = symbols.iter().find(|row| row["name"] == "Day").unwrap();
    assert_eq!(day["children"][0]["name"], "supports order");
    assert!(
        replies[&7]["result"]["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Supports equality and order")
    );
}
