use rava_lsp::Server;
use rava_tooling::workspace::uri_from_path;
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rava-lsp-scope-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        for child in ["first", "second"] {
            fs::create_dir(path.join(child)).unwrap();
        }
        Self(path)
    }
    fn folder(&self, name: &str) -> Value {
        json!({"uri":uri_from_path(&self.0.join(name)).unwrap(),"name":name})
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn initialize(server: &mut Server, params: Value) -> Value {
    server
        .handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":params}))
        .remove(0)
}
fn roots(server: &Server) -> Vec<PathBuf> {
    server
        .workspace
        .selected_project_roots()
        .map(PathBuf::from)
        .collect()
}

#[test]
fn initialization_precedence_preserves_explicit_empty_scope() {
    let fixture = Fixture::new();
    for folders in [Value::Null, json!([])] {
        let mut server = Server::default();
        let reply = initialize(
            &mut server,
            json!({"workspaceFolders":folders,"rootUri":"https://ignored.invalid","rootPath":"also ignored"}),
        );
        assert!(reply.get("result").is_some(), "{reply}");
        assert!(roots(&server).is_empty());
    }
    let mut server = Server::default();
    let reply = initialize(
        &mut server,
        json!({"workspaceFolders":[fixture.folder("first")],"rootUri":fixture.folder("second")["uri"]}),
    );
    assert_eq!(
        reply["result"]["capabilities"]["workspace"]["workspaceFolders"]["supported"],
        true
    );
    assert_eq!(
        roots(&server),
        [fixture.0.join("first").canonicalize().unwrap()]
    );
    let mut server = Server::default();
    assert!(
        initialize(
            &mut server,
            json!({"rootUri":null,"rootPath":fixture.0.join("first")})
        )
        .get("result")
        .is_some()
    );
    assert!(roots(&server).is_empty());
    let mut server = Server::default();
    assert!(
        initialize(&mut server, json!({"rootPath":fixture.0.join("first")}))
            .get("result")
            .is_some()
    );
    assert_eq!(
        roots(&server),
        [fixture.0.join("first").canonicalize().unwrap()]
    );
}

#[test]
fn failed_initialize_is_atomic_and_can_be_corrected() {
    let fixture = Fixture::new();
    let mut server = Server::default();
    server
        .workspace
        .set_project_roots(&[fixture.0.join("first")])
        .unwrap();
    let before = roots(&server);
    let reply = initialize(
        &mut server,
        json!({"workspaceFolders":[fixture.folder("second"),{"uri":"https://invalid.example","name":"invalid"}]}),
    );
    assert_eq!(reply["error"]["code"], -32602);
    assert_eq!(roots(&server), before);
    assert!(
        initialize(
            &mut server,
            json!({"rootUri":fixture.folder("second")["uri"]})
        )
        .get("result")
        .is_some()
    );
    assert_eq!(
        roots(&server),
        [fixture.0.join("second").canonicalize().unwrap()]
    );
}

#[test]
fn folder_changes_are_atomic_and_keep_unsaved_documents() {
    let fixture = Fixture::new();
    let mut server = Server::default();
    assert!(
        initialize(
            &mut server,
            json!({"workspaceFolders":[fixture.folder("first"),fixture.folder("first")]})
        )
        .get("result")
        .is_some()
    );
    assert_eq!(roots(&server).len(), 1);
    let uri = uri_from_path(&fixture.0.join("first/main.rava")).unwrap();
    server
        .workspace
        .open(&uri, 7, "def main() ret Int =\n  return 42\n")
        .unwrap();
    let before = roots(&server);
    let reply = server.handle(&json!({"jsonrpc":"2.0","method":"workspace/didChangeWorkspaceFolders","params":{"event":{"removed":[fixture.folder("first")],"added":[{"uri":"https://invalid.example","name":"invalid"}]}}}));
    assert_eq!(reply[0]["method"], "window/logMessage");
    assert_eq!(roots(&server), before);
    server.handle(&json!({"jsonrpc":"2.0","method":"workspace/didChangeWorkspaceFolders","params":{"event":{"removed":[fixture.folder("first")],"added":[fixture.folder("second")]}}}));
    assert_eq!(
        roots(&server),
        [fixture.0.join("second").canonicalize().unwrap()]
    );
    assert_eq!(server.workspace.documents()[&uri].version, 7);
}

#[test]
fn initialization_rejects_path_and_folder_limits_without_state_change() {
    let fixture = Fixture::new();
    let mut server = Server::default();
    assert_eq!(
        initialize(
            &mut server,
            json!({"workspaceFolders":vec![fixture.folder("first");33]})
        )["error"]["code"],
        -32602
    );
    assert_eq!(
        initialize(
            &mut server,
            json!({"rootPath":format!("/{}", "x".repeat(16_384))})
        )["error"]["code"],
        -32602
    );
    let file = fixture.0.join("file");
    fs::write(&file, "").unwrap();
    assert_eq!(
        initialize(
            &mut server,
            json!({"rootUri":uri_from_path(&file).unwrap()})
        )["error"]["code"],
        -32602
    );
    assert!(roots(&server).is_empty());
    assert!(initialize(&mut server, json!({})).get("result").is_some());
}

#[test]
fn a_project_in_an_opened_folder_gets_the_missing_module_fix() {
    let fixture = Fixture::new();
    let project = fixture.0.join("first");
    fs::write(
        project.join("rava.toml"),
        "[project]\nname='nested'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='main.rava'\n",
    )
    .unwrap();
    let source = "domain App\nimport Rava.Arguments as Args\ndef main(supplied of Args.Arguments) ret Int =\n  return 42\n";
    fs::write(project.join("main.rava"), source).unwrap();
    let mut server = Server::default();
    // The opened folder holds the project one level down.
    let folder = json!({"uri":uri_from_path(&fixture.0).unwrap(),"name":"all"});
    initialize(&mut server, json!({"workspaceFolders":[folder]}));
    let uri = uri_from_path(&project.join("main.rava")).unwrap();
    let messages = server.handle(&json!({"jsonrpc":"2.0","method":"textDocument/didOpen",
        "params":{"textDocument":{"uri":uri,"version":1,"text":source}}}));
    let published = messages
        .iter()
        .filter(|m| m["method"] == "textDocument/publishDiagnostics")
        .flat_map(|m| {
            m["params"]["diagnostics"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .find(|d| d["code"] == "E_IMPORT")
        .unwrap_or_else(|| panic!("{messages:?}"));
    let reply = server
        .handle(
            &json!({"jsonrpc":"2.0","id":2,"method":"textDocument/codeAction",
            "params":{"textDocument":{"uri":uri},"range":published["range"],
                "context":{"diagnostics":[published]}}}),
        )
        .remove(0);
    let actions = reply["result"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"));
    assert_eq!(
        actions[0]["title"],
        "Add Rava.Arguments to [standard] in rava.toml"
    );
    let changes = actions[0]["edit"]["changes"].as_object().unwrap();
    assert!(
        changes
            .keys()
            .all(|target| target.ends_with("/first/rava.toml"))
    );
}
