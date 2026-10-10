use rava_compiler::{package::ModuleOrigin, standard::StandardContext};
use rava_tooling::{
    editor,
    workspace::{Position, ToolingWorkspace, uri_from_path},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

const MAIN: &str = "domain App\nimport Rava.String as Strings\ndef main() ret Nat =\n  return call Strings.grapheme count(of: \"é\")\n";
const MANIFEST: &str = "[project]\nname='editor'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[standard]\nmodules=['Rava.String']\n[modules]\nApp='app.rava'\n";

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-editor-standard-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn file(&self, name: &str, text: &str) -> String {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        uri_from_path(&path).unwrap()
    }
    fn bundle(&self) -> PathBuf {
        let original = self.0.join("original");
        rava_stdlib::write_payload(&original).unwrap();
        let relocated = self.0.join("relocated library");
        fs::rename(original, &relocated).unwrap();
        relocated
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn position(text: &str, needle: &str) -> Position {
    let prefix = &text[..text.find(needle).unwrap()];
    Position {
        line: prefix.bytes().filter(|b| *b == b'\n').count(),
        character: prefix.rsplit('\n').next().unwrap().encode_utf16().count(),
    }
}
fn range() -> Value {
    json!({"start":{"line":0,"character":0},"end":{"line":1000,"character":0}})
}
fn standard_error(analysis: &rava_tooling::workspace::Analysis) {
    assert!(!analysis.successful);
    assert!(
        analysis
            .diagnostics
            .values()
            .flatten()
            .any(|d| d["code"] == "E_STANDARD_LIBRARY"),
        "{:?}",
        analysis.diagnostics
    );
}

#[test]
fn standalone_and_package_editor_surfaces_use_the_relocated_public_wrappers() {
    let f = Fixture::new();
    let root = f.bundle();
    for package in [false, true] {
        let folder = if package { "package" } else { "standalone" };
        let uri = f.file(&format!("{folder}/app.rava"), MAIN);
        if package {
            f.file(&format!("{folder}/rava.toml"), MANIFEST);
        }
        let mut workspace =
            ToolingWorkspace::with_standard_context(StandardContext::from_root(&root));
        workspace.open(&uri, 1, MAIN).unwrap();
        let analysis = workspace.analyze(&uri).unwrap();
        assert!(analysis.successful, "{:?}", analysis.diagnostics);
        let actual =
            uri_from_path(&fs::canonicalize(root.join("Rava/String.rava")).unwrap()).unwrap();
        assert!(matches!(
            analysis.origins[&actual],
            ModuleOrigin::Standard { .. }
        ));
        let definition = analysis.definition(&uri, position(MAIN, "Strings.grapheme"));
        assert_eq!(definition["uri"], actual);
        let source = &analysis.sources[&actual];
        assert_eq!(
            definition["range"]["start"]["line"],
            position(source.text(), "public def grapheme count").line
        );
        let hover = analysis.hover(&uri, position(MAIN, "Strings.grapheme"));
        assert!(hover.to_string().contains("grapheme count"), "{hover}");
        assert!(hover.to_string().contains("Nat"), "{hover}");
        assert!(!hover.to_string().contains("_rava_"));
        let signature = editor::signature_help(&analysis, &uri, position(MAIN, "\"é\""));
        assert!(
            signature["signatures"][0]["label"]
                .as_str()
                .unwrap()
                .contains("of: String"),
            "{signature}"
        );
        assert!(!signature.to_string().contains("requires"));
        let completion = editor::completion(&analysis, &uri, position(MAIN, "grapheme count(of:"));
        let labels: Vec<_> = completion["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item["label"].as_str())
            .collect();
        for name in [
            "utf8 byte count",
            "scalar count",
            "grapheme count",
            "scalar at",
            "grapheme at",
            "slice scalars",
            "slice graphemes",
            "scalars",
            "graphemes",
            "word segments",
            "words",
            "find substring",
            "normalize string",
            "uppercase string",
            "lowercase string",
            "fold string case",
        ] {
            assert!(labels.contains(&name), "{name}: {labels:?}");
        }
        assert!(!completion.to_string().contains("_rava_"));
        let cached = workspace.analyze(&uri).unwrap();
        assert!(Arc::ptr_eq(&analysis, &cached));
        assert!(workspace.cache_statistics().analysis_hits >= 1);
        assert!(!analysis.configuration.is_empty());
        assert_eq!(analysis.configuration, cached.configuration);
        assert!(
            analysis
                .interfaces
                .keys()
                .any(|owner| owner.domain() == Some("Rava.String"))
        );
    }
}

#[test]
fn direct_source_after_cached_import_keeps_symbols_bound_to_its_snapshot() {
    let f = Fixture::new();
    let root = f.bundle();
    let uri = f.file("app.rava", MAIN);
    let mut workspace = ToolingWorkspace::with_standard_context(StandardContext::from_root(&root));
    assert!(workspace.analyze(&uri).unwrap().successful);
    let installed =
        uri_from_path(&fs::canonicalize(root.join("Rava/String.rava")).unwrap()).unwrap();
    let direct = workspace.analyze(&installed).unwrap();
    assert!(direct.successful, "{:?}", direct.diagnostics);
    let symbols = editor::symbols(&direct, &installed);
    assert!(
        symbols
            .as_array()
            .unwrap()
            .iter()
            .any(|symbol| symbol["name"] == "grapheme count"),
        "{symbols}"
    );
    assert_eq!(
        editor::code_actions(&direct, &installed, &range()),
        json!([])
    );
}

#[test]
fn public_signatures_keep_index_option_outcome_and_string_vocabulary() {
    let f = Fixture::new();
    let root = f.bundle();
    let mut workspace = ToolingWorkspace::with_standard_context(StandardContext::from_root(root));
    for (name, result, call, cursor, expected) in [
        (
            "scalar",
            "Option of String",
            "S.scalar at(in: \"é\", at: call index(value: 0))",
            "at: call index",
            vec!["in: String", "at: Index", "Option of String"],
        ),
        (
            "slice",
            "Outcome of String because S.StringRangeIssue",
            "S.slice scalars(from: \"é\", range: S.ScalarRange { start: call index(value: 0), until: call index(value: 1) })",
            "S.ScalarRange {",
            vec![
                "from: String",
                "range: Rava.String.ScalarRange",
                "Outcome of String because Rava.String.StringRangeIssue",
            ],
        ),
    ] {
        let text =
            format!("import Rava.String as S\ndef main() ret {result} =\n  return call {call}\n");
        let uri = f.file(&format!("{name}.rava"), &text);
        let analysis = workspace.analyze(&uri).unwrap();
        assert!(analysis.successful, "{:?}", analysis.diagnostics);
        let signature = editor::signature_help(&analysis, &uri, position(&text, cursor));
        let label = signature["signatures"][0]["label"].as_str().unwrap();
        for expected in expected {
            assert!(label.contains(expected), "{label}");
        }
        assert!(!label.contains("Text"));
        assert!(!label.contains("requires"));
    }
}

#[test]
fn admitted_bundle_changes_configuration_and_relocation_preserves_identity() {
    let f = Fixture::new();
    let root = f.bundle();
    let uri = f.file(
        "app.rava",
        "domain App\ndef main() ret Int =\n  return 42\n",
    );
    f.file(
        "rava.toml",
        &MANIFEST.replace("[standard]\nmodules=['Rava.String']\n", ""),
    );
    let mut workspace = ToolingWorkspace::with_standard_context(StandardContext::from_root(&root));
    let ordinary = workspace.analyze(&uri).unwrap();
    assert!(ordinary.successful);
    f.file("rava.toml", MANIFEST);
    let admitted = workspace.analyze(&uri).unwrap();
    assert!(admitted.successful);
    assert_ne!(admitted.configuration, ordinary.configuration);
    let moved = f.0.join("moved again");
    fs::rename(&root, &moved).unwrap();
    standard_error(&workspace.analyze(&uri).unwrap());
    let mut relocated = ToolingWorkspace::with_standard_context(StandardContext::from_root(moved));
    let relocated = relocated.analyze(&uri).unwrap();
    assert!(relocated.successful);
    assert_eq!(admitted.configuration, relocated.configuration);
    assert_eq!(admitted.interfaces, relocated.interfaces);
}

#[test]
fn installed_sources_and_aliases_refuse_overlays_and_edits() {
    let f = Fixture::new();
    let root = f.bundle();
    let installed = root.join("Rava/String.rava");
    let original = fs::read_to_string(&installed).unwrap();
    let mut paths = vec![installed.clone(), root.join("Rava/../Rava/String.rava")];
    #[cfg(unix)]
    {
        let hard = f.0.join("hard.rava");
        let symbolic = f.0.join("symbolic.rava");
        fs::hard_link(&installed, &hard).unwrap();
        std::os::unix::fs::symlink(&installed, &symbolic).unwrap();
        paths.extend([hard, symbolic]);
    }
    for path in paths {
        let uri = uri_from_path(&path).unwrap();
        let mut workspace =
            ToolingWorkspace::with_standard_context(StandardContext::from_root(&root));
        assert!(
            workspace
                .open(&uri, 1, "def main() ret Int =\n  return 42\n")
                .is_err()
        );
        workspace.open(&uri, 1, &original).unwrap();
        assert!(
            workspace
                .change(&uri, 2, &original)
                .unwrap_err()
                .to_string()
                .contains("read-only")
        );
        assert!(
            workspace
                .format(&uri)
                .unwrap_err()
                .to_string()
                .contains("read-only")
        );
        let analysis = workspace.analyze(&uri).unwrap();
        let canonical = ToolingWorkspace::canonical_uri(&uri).unwrap();
        assert!(analysis.successful, "{:?}", analysis.diagnostics);
        assert!(matches!(
            analysis.origins[&canonical],
            ModuleOrigin::Standard { .. }
        ));
        assert_eq!(analysis.sources[&canonical].text(), original);
        assert_eq!(
            editor::code_actions(&analysis, &canonical, &range()),
            json!([])
        );
        assert_eq!(workspace.documents()[&canonical].version, 1);
        assert_eq!(fs::read_to_string(&installed).unwrap(), original);
    }
}

#[test]
fn warm_cache_revalidates_catalog_source_and_removal_before_reuse() {
    for (relative, remove) in [
        ("catalog.json", false),
        ("Rava/String.rava", false),
        ("catalog.json", true),
        ("Rava/String.rava", true),
    ] {
        let f = Fixture::new();
        let root = f.bundle();
        let uri = f.file("app.rava", MAIN);
        let mut workspace =
            ToolingWorkspace::with_standard_context(StandardContext::from_root(&root));
        let first = workspace.analyze(&uri).unwrap();
        assert!(first.successful);
        assert!(Arc::ptr_eq(&first, &workspace.analyze(&uri).unwrap()));
        let path = root.join(relative);
        let saved = fs::read(&path).unwrap();
        if remove {
            fs::remove_file(&path).unwrap();
        } else {
            fs::write(&path, b"tampered").unwrap();
        }
        let failed = workspace.analyze(&uri).unwrap();
        standard_error(&failed);
        assert!(!Arc::ptr_eq(&first, &failed));
        assert!(failed.facts.is_empty());
        let completions = editor::completion(&failed, &uri, position(MAIN, "grapheme count(of:"));
        assert!(!completions.to_string().contains("Strings.grapheme count"));
        fs::write(&path, saved).unwrap();
        assert!(workspace.analyze(&uri).unwrap().successful);
    }
}

#[test]
fn imported_project_diagnostics_follow_current_unicode_overlay_bytes() {
    let f = Fixture::new();
    let root = f.bundle();
    f.file("rava.toml", &format!("{MANIFEST}Helper='helper.rava'\n"));
    let app = f.file(
        "app.rava",
        "domain App\nimport Helper as H\ndef main() ret Nat =\n  return call H.count()\n",
    );
    let original = "domain Helper\nimport Rava.String as S\npublic def count() ret Nat =\n  return call S.scalar count(of: \"é\")\n";
    let helper = f.file("helper.rava", original);
    let mut workspace = ToolingWorkspace::with_standard_context(StandardContext::from_root(root));
    assert!(workspace.analyze(&app).unwrap().successful);
    let changed = original
        .replace("\n", "\r\n")
        .replace("return call", "# café 🌱\r\n  return call")
        .replace("\"é\"", "true");
    workspace.open(&helper, 1, &changed).unwrap();
    let analysis = workspace.analyze(&app).unwrap();
    assert!(!analysis.successful);
    assert_eq!(analysis.sources[&helper].text(), changed);
    let diagnostic = analysis.diagnostics[&helper]
        .iter()
        .find(|d| d["code"] == "E_TYPE")
        .unwrap();
    assert_eq!(
        diagnostic["range"]["start"],
        position(&changed, "true").json()
    );
    assert!(analysis.diagnostics[&app].is_empty());
    workspace.change(&helper, 2, original).unwrap();
    assert!(workspace.analyze(&app).unwrap().successful);
    assert_eq!(
        fs::read_to_string(f.0.join("helper.rava")).unwrap(),
        original
    );
}

#[test]
fn independent_documents_and_packages_keep_standard_selection_lazy() {
    let f = Fixture::new();
    for root in [
        PathBuf::from(""),
        PathBuf::from("relative"),
        f.0.join("missing"),
    ] {
        let mut workspace =
            ToolingWorkspace::with_standard_context(StandardContext::from_root(root));
        let uri = f.file("plain.rava", "def main() ret Int =\n  return 42\n");
        assert!(workspace.analyze(&uri).unwrap().successful);
        assert_eq!(workspace.format(&uri).unwrap(), json!([]));
        f.file(
            "project/rava.toml",
            &MANIFEST.replace("[standard]\nmodules=['Rava.String']\n", ""),
        );
        let uri = f.file(
            "project/app.rava",
            "domain App\ndef main() ret Int =\n  return 42\n",
        );
        assert!(workspace.analyze(&uri).unwrap().successful);
    }
}

#[test]
fn incomplete_standard_call_ranks_canonical_string_bindings() {
    let f = Fixture::new();
    let root = f.bundle();
    let text = "domain App\nimport Rava.String as Strings\ndef inspect(words of String, count of Int) ret Nat =\n  return call Strings.grapheme count(of: )\n";
    for package in [false, true] {
        let folder = if package { "package" } else { "standalone" };
        let uri = f.file(&format!("{folder}/app.rava"), text);
        if package {
            f.file(&format!("{folder}/rava.toml"), MANIFEST);
        }
        let mut workspace =
            ToolingWorkspace::with_standard_context(StandardContext::from_root(&root));
        workspace.open(&uri, 1, text).unwrap();
        let analysis = workspace.analyze(&uri).unwrap();
        let cursor = position(text, ")\n");
        let completion = editor::completion(&analysis, &uri, cursor);
        let items = completion
            .as_array()
            .or_else(|| completion["items"].as_array())
            .unwrap();
        for (name, rank) in [("words", "0:words"), ("count", "1:count")] {
            assert!(
                items
                    .iter()
                    .any(|item| item["label"] == name && item["sortText"] == rank),
                "{completion}"
            );
        }
        let help = editor::signature_help(&analysis, &uri, cursor);
        assert!(
            help["signatures"][0]["label"]
                .as_str()
                .unwrap()
                .contains("of: String"),
            "{help}"
        );
    }
}
