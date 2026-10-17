use rava_tooling::{
    editor,
    workspace::{ToolingWorkspace, uri_from_path},
};
use serde_json::json;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
const SOURCE: &str = "domain App\ndef main() ret Int =\n  return 42\n";
const MANIFEST: &str = "[project]\nname='scope'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='main.rava'\n";
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-tooling-scope-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        for name in ["one", "two"] {
            fs::create_dir(root.join(name)).unwrap();
            fs::write(root.join(name).join("rava.toml"), MANIFEST).unwrap();
            fs::write(root.join(name).join("main.rava"), SOURCE).unwrap();
        }
        Self(root)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn uri(&self, name: &str) -> String {
        uri_from_path(&self.path(name)).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn project_removal_revokes_open_authority_and_readding_restores_it() {
    let fixture = Fixture::new();
    let uri = fixture.uri("one/main.rava");
    let mut workspace = ToolingWorkspace::default();
    workspace.set_project_roots(&[fixture.path("one")]).unwrap();
    workspace.open(&uri, 1, SOURCE).unwrap();
    assert!(workspace.analyze(&uri).unwrap().successful);
    workspace.set_project_roots(&[]).unwrap();
    assert!(workspace.analyze(&uri).is_err());
    assert!(workspace.format(&uri).is_err());
    assert_eq!(workspace.documents()[&uri].version, 1);
    workspace.set_project_roots(&[fixture.path("one")]).unwrap();
    assert!(workspace.analyze(&uri).unwrap().successful);
    assert!(workspace.format(&uri).is_ok());
    workspace.set_project_roots(&[]).unwrap();
    workspace.close(&uri).unwrap();
    assert!(workspace.analyze(&uri).unwrap().successful);
}

#[cfg(unix)]
#[test]
fn aliased_open_document_keeps_project_authority_until_close() {
    use rava_compiler::package::ModuleOrigin;
    use std::sync::Arc;

    let fixture = Fixture::new();
    std::os::unix::fs::symlink(fixture.path("one"), fixture.path("alias")).unwrap();
    let uri = fixture.uri("alias/main.rava");
    let text = "domain App\r\n# olá\r\ndef main() ret Int =\r\n  return 43\r\n";
    let mut workspace = ToolingWorkspace::default();
    workspace.set_project_roots(&[fixture.path("one")]).unwrap();
    workspace.open(&uri, 7, text).unwrap();
    let original = workspace.documents()[&uri].source.clone();
    let analysis = workspace.analyze(&uri).unwrap();
    assert!(analysis.successful);
    assert!(
        matches!(analysis.origins.get(&uri), Some(ModuleOrigin::Project { domain, .. }) if domain == "App")
    );
    assert!(Arc::ptr_eq(&analysis.sources[&uri], &original));
    assert_eq!(
        original.name(),
        fixture.path("alias/main.rava").to_str().unwrap()
    );

    workspace.set_project_roots(&[]).unwrap();
    assert!(workspace.analyze(&uri).is_err());
    assert!(workspace.format(&uri).is_err());
    assert_eq!(workspace.documents()[&uri].version, 7);
    assert!(Arc::ptr_eq(&workspace.documents()[&uri].source, &original));
    workspace
        .set_project_roots(&[fixture.path("alias")])
        .unwrap();
    assert!(workspace.analyze(&uri).unwrap().successful);
    assert!(workspace.format(&uri).is_ok());
    assert_eq!(
        fs::read_to_string(fixture.path("one/main.rava")).unwrap(),
        SOURCE
    );
    workspace.set_project_roots(&[]).unwrap();
    workspace.close(&uri).unwrap();
    assert!(workspace.analyze(&uri).unwrap().successful);
}

#[cfg(unix)]
#[test]
fn aliased_project_diagnostics_retain_the_original_unicode_crlf_snapshot() {
    use rava_compiler::package::ModuleOrigin;
    use std::sync::Arc;

    let fixture = Fixture::new();
    std::os::unix::fs::symlink(fixture.path("one"), fixture.path("alias")).unwrap();
    let uri = fixture.uri("alias/main.rava");
    let text = "domain App\r\n# olá\r\ndef main() ret Int =\r\n  return true\r\n";
    let mut workspace = ToolingWorkspace::default();
    workspace.set_project_roots(&[fixture.path("one")]).unwrap();
    workspace.open(&uri, 3, text).unwrap();
    let original = workspace.documents()[&uri].source.clone();
    let analysis = workspace.analyze(&uri).unwrap();
    assert!(!analysis.successful);
    assert!(
        matches!(analysis.origins.get(&uri), Some(ModuleOrigin::Project { domain, .. }) if domain == "App")
    );
    assert!(Arc::ptr_eq(&analysis.sources[&uri], &original));
    assert_eq!(original.text(), text);
    let diagnostic = &analysis.diagnostics[&uri][0];
    assert_eq!(diagnostic["code"], "E_TYPE");
    assert_eq!(
        diagnostic["range"]["start"],
        json!({"line": 3, "character": 9})
    );
    assert_eq!(
        diagnostic["range"]["end"],
        json!({"line": 3, "character": 13})
    );
    workspace.set_project_roots(&[]).unwrap();
    assert!(workspace.analyze(&uri).is_err());
}

#[test]
fn missing_manifest_preserves_association_until_valid_capture() {
    let fixture = Fixture::new();
    let uri = fixture.uri("one/main.rava");
    let mut workspace = ToolingWorkspace::default();
    workspace.set_project_roots(&[fixture.path("one")]).unwrap();
    workspace.open(&uri, 1, SOURCE).unwrap();
    assert!(workspace.analyze(&uri).unwrap().successful);
    fs::remove_file(fixture.path("one/rava.toml")).unwrap();
    workspace.set_project_roots(&[fixture.path("one")]).unwrap();
    assert!(workspace.analyze(&uri).is_err());
    assert!(workspace.format(&uri).is_err());
    fs::write(fixture.path("one/rava.toml"), MANIFEST).unwrap();
    assert!(workspace.analyze(&uri).unwrap().successful);
}

#[test]
fn unresolved_graph_prevents_outside_standalone_edit_fallback() {
    let fixture = Fixture::new();
    let outside = fixture.uri("outside.rava");
    fs::write(
        fixture.path("outside.rava"),
        "def main() ret Int =\n  return  42\n",
    )
    .unwrap();
    let mut workspace = ToolingWorkspace::default();
    workspace.set_project_roots(&[fixture.path("one")]).unwrap();
    assert!(workspace.analyze(&outside).is_ok());
    fs::write(fixture.path("one/rava.toml"), "[invalid").unwrap();
    assert!(workspace.analyze(&outside).is_err());
    assert!(workspace.format(&outside).is_err());
    fs::write(fixture.path("one/rava.toml"), MANIFEST).unwrap();
    assert!(workspace.format(&outside).is_ok());
}

#[test]
fn valid_application_precedes_another_failed_selected_graph() {
    let fixture = Fixture::new();
    fs::write(fixture.path("two/rava.toml"), "[invalid").unwrap();
    let mut workspace = ToolingWorkspace::default();
    workspace
        .set_project_roots(&[fixture.path("one"), fixture.path("two")])
        .unwrap();
    let uri = fixture.uri("one/main.rava");
    let analysis = workspace.analyze(&uri).unwrap();
    assert!(analysis.successful);
    assert!(workspace.format(&uri).is_ok());
    let actions = editor::code_actions(
        &analysis,
        &uri,
        &json!({"start":{"line":0,"character":0},"end":{"line":3,"character":0}}),
    );
    assert!(actions.is_array());
}

#[test]
fn nested_selected_application_membership_is_ambiguous() {
    let fixture = Fixture::new();
    fs::write(
        fixture.path("rava.toml"),
        MANIFEST.replace("main.rava", "one/main.rava"),
    )
    .unwrap();
    let mut workspace = ToolingWorkspace::default();
    workspace
        .set_project_roots(&[fixture.0.clone(), fixture.path("one")])
        .unwrap();
    let error = workspace
        .analyze(&fixture.uri("one/main.rava"))
        .unwrap_err();
    assert!(error.to_string().contains("select this editor project"));
    assert!(
        error.diagnostics[0]
            .notes
            .iter()
            .any(|note| note.contains("several selected projects"))
    );
}

#[test]
fn a_project_inside_a_selected_folder_is_found() {
    let fixture = Fixture::new();
    let uri = fixture.uri("one/main.rava");
    let mut workspace = ToolingWorkspace::default();
    workspace
        .set_project_roots(std::slice::from_ref(&fixture.0))
        .unwrap();
    workspace.open(&uri, 1, SOURCE).unwrap();
    assert!(workspace.analyze(&uri).unwrap().successful);
    assert!(workspace.format(&uri).is_ok());
    assert_eq!(
        workspace.selected_project_roots().count(),
        1,
        "a found project is not a selected folder"
    );
    // A project that stops listing the document names its manifest, and edits stop.
    fs::write(fixture.path("one/other.rava"), SOURCE).unwrap();
    fs::write(
        fixture.path("one/rava.toml"),
        MANIFEST.replace("main.rava", "other.rava"),
    )
    .unwrap();
    let error = workspace.analyze(&uri).unwrap_err();
    assert!(
        error.diagnostics[0]
            .notes
            .iter()
            .any(|note| note.contains("no longer lists this document")),
        "{error}"
    );
    // Removing the folder drops the found project with it.
    workspace
        .change_project_roots(&[], std::slice::from_ref(&fixture.0))
        .unwrap();
    assert_eq!(workspace.selected_project_roots().count(), 0);
    // A document no project includes, and that was never edited with one, is standalone.
    let loose = fixture.uri("loose.rava");
    fs::write(fixture.path("loose.rava"), SOURCE).unwrap();
    workspace
        .set_project_roots(std::slice::from_ref(&fixture.0))
        .unwrap();
    assert!(workspace.analyze(&loose).unwrap().successful);
}

/// Applies a one-line language-server edit to ASCII `text`.
fn apply(text: &str, change: &serde_json::Value) -> String {
    let offset = |at: &serde_json::Value| {
        let line = at["line"].as_u64().unwrap() as usize;
        let start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
        start + at["character"].as_u64().unwrap() as usize
    };
    let (start, end) = (
        offset(&change["range"]["start"]),
        offset(&change["range"]["end"]),
    );
    format!(
        "{}{}{}",
        &text[..start],
        change["newText"].as_str().unwrap(),
        &text[end..]
    )
}

#[test]
fn a_missing_standard_module_carries_its_manifest_fix() {
    let source = "domain App\nimport Rava.Arguments as Args\ndef main(supplied of Args.Arguments) ret Int =\n  return 42\n";
    for manifest in [
        MANIFEST.to_owned(),
        format!("{MANIFEST}[standard]\nmodules = ['Rava.Json']\n"),
    ] {
        let fixture = Fixture::new();
        fs::write(fixture.path("one/main.rava"), source).unwrap();
        fs::write(fixture.path("one/rava.toml"), &manifest).unwrap();
        let uri = fixture.uri("one/main.rava");
        let bundle = fixture.path("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        let mut workspace = ToolingWorkspace::with_standard_context(
            rava_compiler::standard::StandardContext::from_root(&bundle),
        );
        workspace
            .set_project_roots(std::slice::from_ref(&fixture.0))
            .unwrap();
        workspace.open(&uri, 1, source).unwrap();
        let error = workspace.analyze(&uri).unwrap_err();
        let diagnostics = error
            .lsp_diagnostics(&uri)
            .into_values()
            .flatten()
            .collect::<Vec<_>>();
        let message = diagnostics[0]["message"].as_str().unwrap();
        assert!(
            message.contains("Add Rava.Arguments to [standard] in rava.toml:"),
            "{message}"
        );
        assert!(message.contains("\"Rava.Arguments\"]"), "{message}");
        let fixes = editor::carried_fixes(&json!(diagnostics));
        assert_eq!(fixes.len(), 1, "{diagnostics:?}");
        assert_eq!(
            fixes[0]["title"],
            "Add Rava.Arguments to [standard] in rava.toml"
        );
        let changes = fixes[0]["edit"]["changes"].as_object().unwrap();
        assert_eq!(changes.len(), 1);
        let (target, edits) = changes.iter().next().unwrap();
        assert!(target.ends_with("/one/rava.toml"), "{target}");
        let fixed = apply(&manifest, &edits[0]);
        fs::write(fixture.path("one/rava.toml"), &fixed).unwrap();
        assert!(workspace.analyze(&uri).unwrap().successful, "{fixed}");
    }
}
