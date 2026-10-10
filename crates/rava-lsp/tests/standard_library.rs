use rava_lsp::{read_frame, write_message};
use rava_tooling::workspace::uri_from_path;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

const MAIN: &str = "import Rava.String as Strings\ndef main() ret Nat =\n  return call Strings.grapheme count(of: \"é\")\n";
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-lsp-standard-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn bundle(&self) -> PathBuf {
        let staged = self.0.join("staged");
        rava_stdlib::write_payload(&staged).unwrap();
        let relocated = self.0.join("relocated library");
        fs::rename(staged, &relocated).unwrap();
        relocated
    }
    fn file(&self, name: &str, text: &str) -> String {
        let path = self.0.join(name);
        fs::write(&path, text).unwrap();
        uri_from_path(&path).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Session {
    child: Child,
    input: Option<ChildStdin>,
    replies: mpsc::Receiver<Value>,
    notifications: Vec<Value>,
    next: u64,
}
impl Session {
    fn new(root: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rava-lsp"))
            .env("RAVA_STANDARD_LIBRARY", root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let (send, replies) = mpsc::channel();
        std::thread::spawn(move || {
            while let Some(frame) = read_frame(&mut output).unwrap() {
                if send.send(serde_json::from_slice(&frame).unwrap()).is_err() {
                    break;
                }
            }
        });
        let mut session = Self {
            child,
            input: Some(input),
            replies,
            notifications: vec![],
            next: 0,
        };
        assert!(session.request("initialize", json!({}))["result"]["capabilities"].is_object());
        session
    }
    fn send(&mut self, value: Value) {
        write_message(self.input.as_mut().unwrap(), &value).unwrap();
    }
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
        loop {
            let reply = self
                .replies
                .recv_timeout(Duration::from_secs(60))
                .expect("stdio LSP response");
            if reply["id"] == id {
                return reply;
            }
            self.notifications.push(reply);
        }
    }
    fn open(&mut self, uri: &str, text: &str) {
        self.send(json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"text":text}}}));
    }
    fn change(&mut self, uri: &str, version: i64, text: &str) {
        self.send(json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":version},"contentChanges":[{"text":text}]}}));
    }
    fn finish(mut self) {
        assert!(self.request("shutdown", Value::Null)["result"].is_null());
        self.send(json!({"jsonrpc":"2.0","method":"exit"}));
        self.input.take();
        assert!(self.child.wait().unwrap().success());
        let mut stderr = String::new();
        self.child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        assert!(stderr.is_empty(), "{stderr}");
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn position(text: &str, needle: &str) -> Value {
    let prefix = &text[..text.find(needle).unwrap()];
    json!({"line":prefix.bytes().filter(|b| *b == b'\n').count(),"character":prefix.rsplit('\n').next().unwrap().encode_utf16().count()})
}
fn at(uri: &str, position: Value) -> Value {
    json!({"textDocument":{"uri":uri},"position":position})
}
fn range(uri: &str) -> Value {
    json!({"textDocument":{"uri":uri},"range":{"start":{"line":0,"character":0},"end":{"line":1000,"character":0}},"context":{"diagnostics":[]}})
}

#[test]
fn real_stdio_relocated_bundle_public_features_and_readonly_aliases() {
    let f = Fixture::new();
    let bundle = f.bundle();
    let uri = f.file("main.rava", MAIN);
    let wrapper = bundle.join("Rava/String.rava");
    let real_uri = uri_from_path(&fs::canonicalize(&wrapper).unwrap()).unwrap();
    let text = fs::read_to_string(&wrapper).unwrap();
    let mut session = Session::new(&bundle);
    session.open(&uri, MAIN);
    let completion = session.request(
        "textDocument/completion",
        at(&uri, position(MAIN, "grapheme count(of:")),
    );
    assert!(
        completion["result"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "grapheme count"),
        "{completion}"
    );
    assert!(!completion.to_string().contains("_rava_"));
    let hover = session.request(
        "textDocument/hover",
        at(&uri, position(MAIN, "Strings.grapheme")),
    );
    assert!(
        hover["result"]["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Nat"),
        "{hover}"
    );
    let signature = session.request(
        "textDocument/signatureHelp",
        at(&uri, position(MAIN, "\"é\"")),
    );
    assert!(
        signature["result"]["signatures"][0]["label"]
            .as_str()
            .unwrap()
            .contains("of: String"),
        "{signature}"
    );
    let definition = session.request(
        "textDocument/definition",
        at(&uri, position(MAIN, "Strings.grapheme")),
    );
    assert_eq!(definition["result"]["uri"], real_uri);
    assert_eq!(
        definition["result"]["range"]["start"]["line"],
        position(&text, "public def grapheme count")["line"]
    );
    assert!(
        session
            .notifications
            .iter()
            .filter(|n| n["method"] == "textDocument/publishDiagnostics")
            .all(|n| n["params"]["diagnostics"] == json!([]))
    );
    let mut paths = vec![wrapper.clone()];
    #[cfg(unix)]
    {
        let hard = f.0.join("hard.rava");
        let symbolic = f.0.join("symbolic.rava");
        fs::hard_link(&wrapper, &hard).unwrap();
        std::os::unix::fs::symlink(&wrapper, &symbolic).unwrap();
        paths.extend([hard, symbolic]);
    }
    for path in paths {
        let uri = uri_from_path(&path).unwrap();
        session.open(&uri, &text);
        let symbols = session.request("textDocument/documentSymbol", at(&uri, Value::Null));
        assert!(
            symbols["result"]
                .as_array()
                .unwrap()
                .iter()
                .any(|symbol| symbol["name"] == "grapheme count"),
            "{symbols}"
        );
        let hover = session.request(
            "textDocument/hover",
            at(&uri, position(&text, "grapheme count(of value")),
        );
        assert!(hover["result"].is_object(), "{hover}");
        let formatting = session.request(
            "textDocument/formatting",
            json!({"textDocument":{"uri":uri},"options":{"tabSize":2,"insertSpaces":true}}),
        );
        assert_eq!(formatting["error"]["code"], -32803);
        assert!(formatting.to_string().contains("read-only"));
        assert_eq!(
            session.request("textDocument/codeAction", range(&uri))["result"],
            json!([])
        );
        session.notifications.clear();
        session.change(&uri, 2, "def main() ret Int =\n  return 42\n");
        let symbols = session.request("textDocument/documentSymbol", at(&uri, Value::Null));
        assert!(
            symbols["result"]
                .as_array()
                .unwrap()
                .iter()
                .any(|symbol| symbol["name"] == "grapheme count")
        );
        assert!(session.notifications.iter().any(|n| {
            n["method"] == "window/logMessage"
                && n["params"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("read-only")
        }));
    }
    assert_eq!(fs::read_to_string(wrapper).unwrap(), text);
    session.finish();
}

#[test]
fn real_stdio_warm_analysis_observes_bundle_tamper_and_removal() {
    let f = Fixture::new();
    let bundle = f.bundle();
    let uri = f.file("main.rava", MAIN);
    let mut session = Session::new(&bundle);
    session.open(&uri, MAIN);
    let hover_params = at(&uri, position(MAIN, "Strings.grapheme"));
    assert!(session.request("textDocument/hover", hover_params.clone())["result"].is_object());
    assert!(session.request("textDocument/hover", hover_params.clone())["result"].is_object());
    for (index, (relative, remove)) in [
        ("catalog.json", false),
        ("Rava/String.rava", false),
        ("catalog.json", true),
        ("Rava/String.rava", true),
    ]
    .into_iter()
    .enumerate()
    {
        let path = bundle.join(relative);
        let bytes = fs::read(&path).unwrap();
        if remove {
            fs::remove_file(&path).unwrap();
        } else {
            fs::write(&path, b"tampered").unwrap();
        }
        session.notifications.clear();
        session.change(&uri, 2 + index as i64, MAIN);
        assert!(session.request("textDocument/hover", hover_params.clone())["result"].is_null());
        assert!(
            session
                .notifications
                .iter()
                .any(|n| n["params"]["diagnostics"]
                    .as_array()
                    .is_some_and(|ds| ds.iter().any(|d| d["code"] == "E_STANDARD_LIBRARY"))),
            "{:?}",
            session.notifications
        );
        let completion = session.request(
            "textDocument/completion",
            at(&uri, position(MAIN, "grapheme count(of:")),
        );
        assert!(
            !completion.to_string().contains("grapheme count"),
            "{completion}"
        );
        fs::write(path, bytes).unwrap();
        assert!(session.request("textDocument/hover", hover_params.clone())["result"].is_object());
    }
    session.finish();
}

#[test]
fn real_stdio_unrelated_document_does_not_load_missing_standard_library() {
    let f = Fixture::new();
    let text = "def main() ret Int =\n  return 42\n";
    let uri = f.file("plain.rava", text);
    let mut session = Session::new(&f.0.join("absent"));
    session.open(&uri, text);
    let symbols = session.request("textDocument/documentSymbol", at(&uri, Value::Null));
    assert_eq!(symbols["result"][0]["name"], "main");
    assert!(
        session
            .notifications
            .iter()
            .all(|n| !n.to_string().contains("E_STANDARD_LIBRARY"))
    );
    session.finish();
}

#[test]
fn stdio_call_assistance_instantiates_generics_after_unsaved_edits() {
    let fixture = Fixture::new();
    let mut session = Session::new(&fixture.bundle());
    let text = "# é😀\r\ndef choose with any T(first left of T, second right of T) ret T =\r\n  return left\r\ndef inspect(count of Int, words of String) ret Int =\r\n  return call choose(first: count, second: \r\n";
    let uri = fixture.file("calls.rava", "# saved version\n");
    session.open(&uri, text);
    for (version, current, expected, candidate) in [
        (2, text.to_string(), "Int", "count"),
        (
            3,
            text.replace(
                "ret Int =\r\n  return call",
                "ret String =\r\n  return call",
            )
            .replace("first: count", "first: words"),
            "String",
            "words",
        ),
    ] {
        session.change(&uri, version, &current);
        let byte = current.rfind("second: ").unwrap() + "second: ".len();
        let prefix = &current[..byte];
        let cursor = json!({"line":prefix.bytes().filter(|b| *b == b'\n').count(), "character":prefix.rsplit('\n').next().unwrap().encode_utf16().count()});
        let params = json!({"textDocument":{"uri":uri},"position":cursor});
        let signature = session.request("textDocument/signatureHelp", params.clone());
        assert!(
            signature["result"]["signatures"][0]["label"]
                .as_str()
                .unwrap()
                .contains(&format!("second: {expected}")),
            "{signature}"
        );
        let completion = session.request("textDocument/completion", params);
        let values = completion["result"]
            .as_array()
            .or_else(|| completion["result"]["items"].as_array())
            .unwrap();
        assert!(
            values
                .iter()
                .any(|item| item["label"] == candidate
                    && item["sortText"] == format!("0:{candidate}")),
            "{completion}"
        );
        let opposite = if candidate == "count" {
            "words"
        } else {
            "count"
        };
        assert!(
            values.iter().any(
                |item| item["label"] == opposite && item["sortText"] == format!("1:{opposite}")
            ),
            "{completion}"
        );
    }
    assert_eq!(
        fs::read_to_string(fixture.0.join("calls.rava")).unwrap(),
        "# saved version\n"
    );
    session.finish();
}
