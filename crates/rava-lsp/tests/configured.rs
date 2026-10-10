use rava_lsp::Server;
use rava_tooling::workspace::ToolingWorkspace;
use serde_json::{Value, json};
use std::sync::Arc;

#[path = "../../rava-tooling/test_support/configured.rs"]
mod fixture;
use fixture::{APP, Fixture};

fn initialize(server: &mut Server, fixture: &Fixture, row: Option<&str>) -> Value {
    let mut settings = json!({"toolchain":fixture.selection});
    if let Some(row) = row {
        settings["configuration"] = row.into();
    }
    server.handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"rootPath":fixture.root,"initializationOptions":{"rava":settings}}})).remove(0)
}
fn notify(server: &mut Server, method: &str, params: Value) -> Vec<Value> {
    server.handle(&json!({"jsonrpc":"2.0","method":method,"params":params}))
}
fn open(server: &mut Server, fixture: &Fixture) {
    notify(
        server,
        "textDocument/didOpen",
        json!({"textDocument":{"uri":fixture.uri("app.rava"),"languageId":"rava","version":1,"text":APP}}),
    );
}
fn server(fixture: &Fixture) -> Server {
    let mut server = Server::default();
    server.workspace = ToolingWorkspace::with_standard_context(fixture.standard.clone());
    server
}

#[test]
fn configured_initialize_and_edits_publish_current_versions_with_exact_named_digest() {
    let fixture = Fixture::new(false);
    fixture.named_rows();
    let digest = fixture.lock(Some("compact"));
    let mut server = server(&fixture);
    let reply = initialize(&mut server, &fixture, Some("compact"));
    assert!(reply.get("result").is_some(), "{reply}");
    open(&mut server, &fixture);
    let uri = fixture.uri("app.rava");
    let first = server.workspace.analyze(&uri).unwrap();
    assert!(first.successful, "{:?}", first.diagnostics);
    assert_eq!(first.configuration, digest);
    assert_eq!(first.input_state(), "locked");
    let file = server.workspace.documents()[&uri].source.file();
    let text = "domain App\r\n# é🌱\r\ndef main() ret Int =\r\n  return true\r\n";
    let replies = notify(
        &mut server,
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":text}]}),
    );
    let diagnostics = replies
        .iter()
        .find(|reply| {
            reply["method"] == "textDocument/publishDiagnostics" && reply["params"]["uri"] == uri
        })
        .unwrap();
    assert_eq!(diagnostics["params"]["version"], 2);
    assert!(
        diagnostics["params"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|diagnostic| diagnostic["code"] == "E_TYPE")
    );
    let error = server.workspace.analyze(&uri).unwrap_err();
    let revised = &server.workspace.documents()[&uri].source;
    assert!(
        error
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "E_TYPE")
    );
    assert!(error.sources.iter().any(|source| source.file() == file
        && source.revision() == revised.revision()
        && source.text() == text));
    assert!(
        error
            .diagnostics
            .iter()
            .flat_map(|diagnostic| &diagnostic.labels)
            .any(|label| revised.slice(label.span).is_ok_and(|value| value == "true"))
    );
    assert_eq!(first.sources[&uri].text(), APP);

    let corrected = text.replace("true", "43");
    let replies = notify(
        &mut server,
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":3},"contentChanges":[{"text":corrected}]}),
    );
    let diagnostics = replies
        .iter()
        .find(|reply| {
            reply["method"] == "textDocument/publishDiagnostics" && reply["params"]["uri"] == uri
        })
        .unwrap();
    assert_eq!(diagnostics["params"]["version"], 3);
    assert_eq!(diagnostics["params"]["diagnostics"], json!([]));
    let second = server.workspace.analyze(&uri).unwrap();
    assert!(second.successful);
    assert_eq!(second.configuration, digest);
    assert_eq!(second.input_state(), "local-preview");
    assert_eq!(second.sources[&uri].file(), file);
    assert_eq!(second.sources[&uri].text(), corrected);
    assert_eq!(first.sources[&uri].text(), APP);
    assert!(Arc::ptr_eq(
        &second,
        &server.workspace.analyze(&uri).unwrap()
    ));
}

#[test]
fn malformed_initialize_is_atomic_and_same_settings_refresh_preserves_old_analysis_on_failure() {
    let fixture = Fixture::new(false);
    fixture.lock(None);
    let mut server = server(&fixture);
    for settings in [
        json!({"toolchain":"relative.json"}),
        json!({"configuration":"compact"}),
        json!({"toolchain":null,"configuration":"compact"}),
        json!([]),
    ] {
        let reply = server.handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"rootPath":fixture.root,"initializationOptions":{"rava":settings}}})).remove(0);
        assert_eq!(reply["error"]["code"], -32602, "{reply}");
        assert!(server.workspace.toolchain_selection().is_none());
        assert!(server.workspace.selected_project_roots().next().is_none());
    }
    assert!(
        initialize(&mut server, &fixture, None)
            .get("result")
            .is_some()
    );
    open(&mut server, &fixture);
    let uri = fixture.uri("app.rava");
    let first = server.workspace.analyze(&uri).unwrap();
    first.metadata().unwrap();
    let changed = APP.replace("42", "43");
    fixture.put("app.rava", &changed);
    notify(
        &mut server,
        "textDocument/didChange",
        json!({"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":changed}]}),
    );
    let settings = json!({"settings":{"rava":{"toolchain":fixture.selection}}});
    let failed = notify(
        &mut server,
        "workspace/didChangeConfiguration",
        settings.clone(),
    );
    assert!(
        failed
            .iter()
            .any(|reply| reply["method"] == "window/logMessage")
    );
    assert_eq!(
        server.workspace.toolchain_selection().unwrap().0,
        fixture.selection
    );
    assert_eq!(server.workspace.documents()[&uri].version, 2);
    assert_eq!(first.sources[&uri].text(), APP);
    fixture.lock(None);
    let refreshed = notify(
        &mut server,
        "workspace/didChangeConfiguration",
        settings.clone(),
    );
    assert!(
        !refreshed
            .iter()
            .any(|reply| reply["method"] == "window/logMessage"),
        "{refreshed:?}"
    );
    let second = server.workspace.analyze(&uri).unwrap();
    assert!(second.successful, "{:?}", second.diagnostics);
    assert_eq!(second.input_state(), "locked");
    assert!(!Arc::ptr_eq(&first, &second));
    let malformed = notify(
        &mut server,
        "workspace/didChangeConfiguration",
        json!({"settings":{"rava":{"configuration":"missing"}}}),
    );
    assert!(
        malformed
            .iter()
            .any(|reply| reply["method"] == "window/logMessage")
    );
    assert!(Arc::ptr_eq(
        &second,
        &server.workspace.analyze(&uri).unwrap()
    ));
    let inlay = notify(
        &mut server,
        "workspace/didChangeConfiguration",
        json!({"settings":{"rava":{"inlayHints":true}}}),
    );
    assert!(
        !inlay
            .iter()
            .any(|reply| reply["method"] == "window/logMessage")
    );
    assert!(Arc::ptr_eq(
        &second,
        &server.workspace.analyze(&uri).unwrap()
    ));
    notify(
        &mut server,
        "workspace/didChangeConfiguration",
        json!({"settings":{"rava":{"toolchain":null,"configuration":null}}}),
    );
    assert!(server.workspace.toolchain_selection().is_none());
    assert_eq!(server.workspace.documents()[&uri].version, 2);
}

#[test]
fn dependency_refusal_keeps_local_syntax_diagnostics_and_saved_locked_originals() {
    let fixture = Fixture::new(true);
    fixture.dependency();
    fixture.lock(None);
    let mut server = server(&fixture);
    assert!(
        initialize(&mut server, &fixture, None)
            .get("result")
            .is_some()
    );
    open(&mut server, &fixture);
    let app = fixture.uri("app.rava");
    let first = server.workspace.analyze(&app).unwrap();
    assert!(first.successful, "{:?}", first.diagnostics);
    let dependency = fixture.uri("child/library.rava");
    let saved = std::fs::read_to_string(fixture.root.join("child/library.rava")).unwrap();
    notify(
        &mut server,
        "textDocument/didOpen",
        json!({"textDocument":{"uri":dependency,"languageId":"rava","version":1,"text":format!("{saved}\n# unsaved dependency\n")}}),
    );
    let replies = notify(
        &mut server,
        "textDocument/didChange",
        json!({"textDocument":{"uri":app,"version":2},"contentChanges":[{"text":"domain App\ndef main() ret Int =\n  return (\n"}]}),
    );
    let published = replies
        .iter()
        .find(|reply| {
            reply["method"] == "textDocument/publishDiagnostics" && reply["params"]["uri"] == app
        })
        .unwrap();
    assert_eq!(published["params"]["version"], 2);
    assert!(
        !published["params"]["diagnostics"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let error = server.workspace.analyze(&app).unwrap_err();
    assert!(
        error
            .sources
            .iter()
            .any(|source| source.file() == server.workspace.documents()[&app].source.file())
    );
    assert_eq!(first.sources[&dependency].text(), saved);
    assert_eq!(first.input_state(), "locked");
}
