use rava_source::identity::ModuleIdentity;
use rava_tooling::{
    cache::{MAX_CACHED_ANALYSES, MAX_CACHED_SOURCES},
    workspace::{Analysis, ToolingWorkspace, uri_from_path},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture {
    root: PathBuf,
    app: String,
    core: String,
}
const CORE: &str = "domain Base\npublic def answer() ret Int =\n  return 41\n";
const MIDDLE: &str =
    "domain Middle\nimport Base as C\npublic def read() ret Int =\n  return call C.answer()\n";
const APP: &str = "domain App\nimport Middle as M\ndef main() ret Int =\n  return call M.read()\n";
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "rava-cache-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let f = Self {
            app: uri_from_path(&root.join("app.rava")).unwrap(),
            core: uri_from_path(&root.join("core.rava")).unwrap(),
            root,
        };
        f.write("rava.toml", "[project]\nname=\"cache\"\nlanguage=\"0.0.1\"\nunicode=\"16.0.0\"\nmarkdown=\"commonmark-0.31.2-safe\"\n[grants]\n[modules]\nApp=\"app.rava\"\nMiddle=\"middle.rava\"\nBase=\"core.rava\"\n");
        f.write("app.rava", APP);
        f.write("middle.rava", MIDDLE);
        f.write("core.rava", CORE);
        f
    }
    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.root.join(name), text).unwrap();
    }
    fn workspace(&self) -> ToolingWorkspace {
        let mut w = ToolingWorkspace::default();
        w.open(&self.app, 1, APP).unwrap();
        w
    }
    fn cold(&self, core: Option<&str>) -> Arc<Analysis> {
        let mut w = self.workspace();
        if let Some(core) = core {
            w.open(&self.core, 1, core).unwrap();
        }
        w.analyze(&self.app).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
fn stable(value: &mut serde_json::Value, analysis: &Analysis) {
    const AUTHORITY: &str = "source evidence must belong to its Analysis snapshot";
    match value {
        serde_json::Value::Object(fields) => {
            if let Some(identity) = fields.get("file_id") {
                // A cold workspace allocates its own file and revision IDs. Verify
                // every physical origin before comparing the semantic evidence.
                let source = analysis
                    .sources
                    .values()
                    .find(|source| {
                        identity.as_u64() == Some(source.file().number())
                            && fields.get("revision").and_then(|value| value.as_u64())
                                == Some(source.revision().number())
                    })
                    .expect(AUTHORITY);
                if fields.contains_key("source")
                    || fields.contains_key("start")
                    || fields.contains_key("end")
                {
                    assert_eq!(
                        fields.get("source").and_then(|value| value.as_str()),
                        Some(source.name()),
                        "{AUTHORITY}"
                    );
                    let byte = |name| {
                        fields
                            .get(name)
                            .and_then(|value| value.as_u64())
                            .and_then(|value| usize::try_from(value).ok())
                            .expect(AUTHORITY)
                    };
                    let span = source.span(byte("start")..byte("end")).expect(AUTHORITY);
                    let start = source.position(span.range().start).unwrap();
                    let end = source.position(span.range().end).unwrap();
                    for (name, expected) in [
                        ("line", start.line),
                        ("column", start.scalar_column),
                        ("utf16_column", start.utf16_column),
                        ("end_line", end.line),
                        ("end_column", end.scalar_column),
                        ("end_utf16_column", end.utf16_column),
                    ] {
                        assert_eq!(
                            fields.get(name).and_then(|value| value.as_u64()),
                            Some(expected as u64),
                            "{AUTHORITY}"
                        );
                    }
                }
                fields.remove("file_id");
                fields.remove("revision");
            }
            for value in fields.values_mut() {
                stable(value, analysis);
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                stable(value, analysis);
            }
        }
        _ => {}
    }
}
fn same(a: &Analysis, b: &Analysis) {
    let mut left = a.semantic_json();
    let mut right = b.semantic_json();
    stable(&mut left, a);
    stable(&mut right, b);
    assert_eq!(left, right);
}

#[test]
fn exact_revision_reuses_analysis_parser_and_formatter() {
    let f = Fixture::new();
    let mut w = f.workspace();
    let a = w.analyze(&f.app).unwrap();
    assert!(a.successful, "{:?}", a.diagnostics);
    let stats = w.cache_statistics();
    let b = w.analyze(&f.app).unwrap();
    assert!(Arc::ptr_eq(&a, &b));
    same(&a, &f.cold(None));
    assert_eq!(w.cache_statistics().parses, stats.parses);
    assert_eq!(w.cache_statistics().checks, 1);
    assert_eq!(w.cache_statistics().analysis_hits, 1);
    let formatted = w.format(&f.app).unwrap();
    assert_eq!(formatted, w.format(&f.app).unwrap());
    assert_eq!(w.cache_statistics().formats, 1);
    assert_eq!(w.cache_statistics().format_hits, 1);
    // Versions are protocol ordering; identical bytes still use the same analysis.
    w.change(&f.app, 2, APP).unwrap();
    assert!(Arc::ptr_eq(&a, &w.analyze(&f.app).unwrap()));
}

#[test]
fn private_edit_retains_importer_facts_and_matches_cold() {
    let f = Fixture::new();
    let mut w = f.workspace();
    w.open(&f.core, 1, CORE).unwrap();
    let a = w.analyze(&f.app).unwrap();
    let changed = CORE.replace("41", "42");
    w.change(&f.core, 2, &changed).unwrap();
    let b = w.analyze(&f.app).unwrap();
    assert!(b.successful);
    assert_eq!(a.interfaces, b.interfaces);
    same(&b, &f.cold(Some(&changed)));
    assert_eq!(w.cache_statistics().invalidated_modules, ["Base"]);
    let app_facts = a
        .facts
        .iter()
        .filter(|f| f.location.uri.ends_with("app.rava"))
        .collect::<Vec<_>>();
    assert!(!app_facts.is_empty());
    for previous in app_facts {
        assert!(b.facts.iter().any(|f| Arc::ptr_eq(previous, f)));
    }
    assert!(w.cache_statistics().reused_facts > 0);
}

#[test]
fn moved_definitions_refresh_locations_even_with_unchanged_interface() {
    let f = Fixture::new();
    let mut w = f.workspace();
    w.open(&f.core, 1, CORE).unwrap();
    let a = w.analyze(&f.app).unwrap();
    let changed = CORE.replace("domain Base\n", "domain Base\n\n# moved declaration\n");
    w.change(&f.core, 2, &changed).unwrap();
    let b = w.analyze(&f.app).unwrap();
    assert_eq!(a.interfaces, b.interfaces);
    same(&b, &f.cold(Some(&changed)));
    let target = b
        .facts
        .iter()
        .find(|fact| fact.identity == "Base.answer" && fact.definition.is_some())
        .unwrap()
        .definition
        .as_ref()
        .unwrap();
    assert_eq!(target.start.line, 3);
    assert!(w.cache_statistics().refreshed_locations > 0);
}

#[test]
fn public_interface_changes_invalidate_transitive_importers() {
    let f = Fixture::new();
    let mut w = f.workspace();
    w.open(&f.core, 1, CORE).unwrap();
    let a = w.analyze(&f.app).unwrap();
    let changed = format!("{CORE}\npublic def second() ret Bool =\n  return true\n");
    w.change(&f.core, 2, &changed).unwrap();
    let b = w.analyze(&f.app).unwrap();
    assert!(b.successful);
    assert_ne!(
        a.interfaces[&ModuleIdentity::Project {
            domain: "Base".into()
        }],
        b.interfaces[&ModuleIdentity::Project {
            domain: "Base".into()
        }]
    );
    same(&b, &f.cold(Some(&changed)));
    assert_eq!(
        w.cache_statistics().invalidated_modules,
        ["App", "Base", "Middle"]
    );
    assert_eq!(w.cache_statistics().reused_facts, 0);
}

const CONCEPT_CORE: &str = "domain Base\npublic closed type Token has\n  code of Int\n  supports order using function key\ndef key(from token of Token) ret Int =\n  return token.code\ndef other key(from token of Token) ret Int =\n  return token.code\npublic def answer() ret Int =\n  return 41\n";

#[test]
fn selected_key_body_edits_refresh_source_and_retain_importer_interfaces() {
    let f = Fixture::new();
    let mut w = f.workspace();
    w.open(&f.core, 1, CONCEPT_CORE).unwrap();
    let first = w.analyze(&f.app).unwrap();
    assert!(first.successful, "{:?}", first.diagnostics);
    let changed = CONCEPT_CORE.replace("return token.code", "return token.code plus 1");
    w.change(&f.core, 2, &changed).unwrap();
    let next = w.analyze(&f.app).unwrap();
    assert!(next.successful, "{:?}", next.diagnostics);
    assert!(!Arc::ptr_eq(&first, &next));
    assert_ne!(first.source_hashes, next.source_hashes);
    assert_eq!(first.interfaces, next.interfaces);
    assert_eq!(w.cache_statistics().invalidated_modules, ["Base"]);
    assert!(w.cache_statistics().reused_facts > 0);
    same(&next, &f.cold(Some(&changed)));
}

#[test]
fn selected_contract_and_private_layout_edits_invalidate_transitive_importers() {
    for changed in [
        CONCEPT_CORE.replace("using function key", "using function other key"),
        CONCEPT_CORE.replace("def key(from", "def key(of"),
        CONCEPT_CORE.replace("supports order", "supports equality"),
        CONCEPT_CORE
            .replace("public closed type", "public type")
            .replace("  supports order using function key\n", ""),
        CONCEPT_CORE.replace("code of Int", "code of Int\n  and label of String"),
    ] {
        let f = Fixture::new();
        let mut w = f.workspace();
        w.open(&f.core, 1, CONCEPT_CORE).unwrap();
        let first = w.analyze(&f.app).unwrap();
        assert!(first.successful, "{:?}", first.diagnostics);
        w.change(&f.core, 2, &changed).unwrap();
        let next = w.analyze(&f.app).unwrap();
        assert!(next.successful, "{:?}", next.diagnostics);
        assert_ne!(
            first.interfaces[&ModuleIdentity::Project {
                domain: "Base".into()
            }],
            next.interfaces[&ModuleIdentity::Project {
                domain: "Base".into()
            }]
        );
        assert_eq!(
            w.cache_statistics().invalidated_modules,
            ["App", "Base", "Middle"]
        );
        assert_eq!(w.cache_statistics().reused_facts, 0);
        same(&next, &f.cold(Some(&changed)));
    }
}

#[test]
fn private_key_result_layout_changes_refresh_warm_and_cold_interfaces() {
    let first_source = "domain Base\nalias Scalar to Int\ntype HiddenKey has\n  ordinal of Scalar\npublic closed type Token has\n  code of Int\n  supports equality using function key\ndef key(from token of Token) ret HiddenKey =\n  return HiddenKey {ordinal: token.code}\npublic def answer() ret Int =\n  return 41\n";
    let f = Fixture::new();
    let mut w = f.workspace();
    w.open(&f.core, 1, first_source).unwrap();
    let first = w.analyze(&f.app).unwrap();
    assert!(first.successful, "{:?}", first.diagnostics);
    let changed = first_source.replace("ordinal of Scalar", "private ordinal of Scalar");
    w.change(&f.core, 2, &changed).unwrap();
    let next = w.analyze(&f.app).unwrap();
    assert!(next.successful, "{:?}", next.diagnostics);
    assert_ne!(
        first.interfaces[&ModuleIdentity::Project {
            domain: "Base".into()
        }],
        next.interfaces[&ModuleIdentity::Project {
            domain: "Base".into()
        }]
    );
    assert_eq!(
        w.cache_statistics().invalidated_modules,
        ["App", "Base", "Middle"]
    );
    same(&next, &f.cold(Some(&changed)));
}

#[test]
fn exported_rule_fingerprint_changes_invalidate_dependents() {
    let f = Fixture::new();
    let first = format!("{CORE}\npublic rule positive for Int =\n  it > 0\n");
    let second = first.replace("it > 0", "it > 1");
    let mut w = f.workspace();
    w.open(&f.core, 1, &first).unwrap();
    let a = w.analyze(&f.app).unwrap();
    w.change(&f.core, 2, &second).unwrap();
    let b = w.analyze(&f.app).unwrap();
    assert!(a.successful && b.successful);
    assert_ne!(
        a.interfaces[&ModuleIdentity::Project {
            domain: "Base".into()
        }],
        b.interfaces[&ModuleIdentity::Project {
            domain: "Base".into()
        }]
    );
    assert_eq!(
        w.cache_statistics().invalidated_modules,
        ["App", "Base", "Middle"]
    );
    same(&b, &f.cold(Some(&second)));
}

#[test]
fn changed_import_graph_invalidates_old_and_new_closures() {
    let f = Fixture::new();
    let mut w = f.workspace();
    w.analyze(&f.app).unwrap();
    f.write(
        "middle.rava",
        "domain Middle\npublic def read() ret Int =\n  return 41\n",
    );
    let changed = w.analyze(&f.app).unwrap();
    assert!(changed.successful);
    same(&changed, &f.cold(None));
    assert_eq!(w.cache_statistics().invalidated_modules, ["App", "Middle"]);
    f.write("middle.rava", MIDDLE);
    let restored = w.analyze(&f.app).unwrap();
    same(&restored, &f.cold(None));
}

#[test]
fn failed_revision_has_current_diagnostics_and_retains_successful_baseline() {
    let f = Fixture::new();
    let mut w = f.workspace();
    w.open(&f.core, 1, CORE).unwrap();
    let a = w.analyze(&f.app).unwrap();
    let invalid = CORE.replace("41", "false");
    w.change(&f.core, 2, &invalid).unwrap();
    let failure = w.analyze(&f.app).unwrap();
    assert!(!failure.successful);
    assert!(failure.facts.is_empty());
    let cold = f.cold(Some(&invalid));
    assert_eq!(failure.sources[&f.core].revision().number(), 1);
    assert_eq!(cold.sources[&f.core].revision().number(), 0);
    same(&failure, &cold);
    assert!(
        failure.diagnostics[&f.core]
            .iter()
            .any(|d| d["code"] == "E_TYPE")
    );
    assert!(Arc::ptr_eq(&failure, &w.analyze(&f.app).unwrap()));
    w.change(&f.core, 3, &CORE.replace("41", "43")).unwrap();
    let fixed = w.analyze(&f.app).unwrap();
    assert!(fixed.successful);
    assert_eq!(a.interfaces, fixed.interfaces);
    assert!(w.cache_statistics().reused_facts > 0);
}

#[test]
fn semantic_comparison_validates_current_origins_before_normalizing_snapshot_ids() {
    let f = Fixture::new();
    let mut workspace = f.workspace();
    let core = format!("# pré😸\r\n{}", CORE.replace('\n', "\r\n"));
    workspace.open(&f.core, 1, &core).unwrap();
    workspace.analyze(&f.app).unwrap();
    workspace
        .change(&f.core, 2, &core.replace("41", "false"))
        .unwrap();
    let analysis = workspace.analyze(&f.app).unwrap();
    let original =
        analysis.diagnostics[&f.core][0]["data"]["explanation"]["facts"][0]["origin"].clone();
    let promised = analysis.sources[&f.core].text().find("ret Int").unwrap() + 4;
    assert_eq!(original["start"], serde_json::json!(promised));
    assert_eq!(original["end"], serde_json::json!(promised + 3));
    let mut current = original.clone();
    stable(&mut current, &analysis);
    let mut expected = original.clone();
    expected.as_object_mut().unwrap().remove("file_id");
    expected.as_object_mut().unwrap().remove("revision");
    assert_eq!(current, expected);

    for (name, invalid) in [
        ("file_id", serde_json::json!(u64::MAX)),
        ("revision", serde_json::json!(0)),
        ("source", serde_json::json!("another-source.rava")),
        ("start", serde_json::json!(5)),
        (
            "end",
            serde_json::json!(analysis.sources[&f.core].text().len() + 1),
        ),
        ("utf16_column", serde_json::json!(0)),
    ] {
        let mut stale = original.clone();
        stale[name] = invalid;
        let before = stale.clone();
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            stable(&mut stale, &analysis);
        }))
        .expect_err("invalid source evidence must be refused before normalization");
        assert_eq!(stale, before);
        let message = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap();
        assert!(
            message.contains("source evidence must belong to its Analysis snapshot"),
            "{name}: {message}"
        );
    }
}

#[test]
fn manifest_configuration_and_removed_files_cannot_reuse_stale_analysis() {
    let f = Fixture::new();
    let mut w = f.workspace();
    let a = w.analyze(&f.app).unwrap();
    let manifest = std::fs::read_to_string(f.root.join("rava.toml")).unwrap();
    f.write(
        "rava.toml",
        &manifest.replace("name=\"cache\"", "name=\"changed\""),
    );
    let b = w.analyze(&f.app).unwrap();
    assert!(!Arc::ptr_eq(&a, &b));
    same(&b, &f.cold(None));
    assert_eq!(
        w.cache_statistics().invalidated_modules,
        ["App", "Base", "Middle"]
    );
    std::fs::remove_file(f.root.join("core.rava")).unwrap();
    let absent = w.analyze(&f.app).unwrap();
    assert!(!absent.successful);
    assert!(absent.facts.is_empty());
    w.open(&f.core, 1, CORE).unwrap();
    assert!(w.analyze(&f.app).unwrap().successful);
    w.close(&f.core).unwrap();
    assert!(!w.analyze(&f.app).unwrap().successful);
    f.write("core.rava", CORE);
    assert!(w.analyze(&f.app).unwrap().successful);
}

#[test]
fn deterministic_lru_eviction_only_removes_an_optimization() {
    let f = Fixture::new();
    std::fs::remove_file(f.root.join("rava.toml")).unwrap();
    let mut w = ToolingWorkspace::with_cache_limits(2, 2).unwrap();
    let mut uris = Vec::new();
    for i in 1..=3 {
        let path = f.root.join(format!("{i}.rava"));
        std::fs::write(&path, format!("def main() ret Int =\n  return {i}\n")).unwrap();
        uris.push(uri_from_path(&path).unwrap());
    }
    let a = w.analyze(&uris[0]).unwrap();
    let b = w.analyze(&uris[1]).unwrap();
    assert!(Arc::ptr_eq(&a, &w.analyze(&uris[0]).unwrap()));
    w.analyze(&uris[2]).unwrap();
    assert!(Arc::ptr_eq(&a, &w.analyze(&uris[0]).unwrap()));
    let recomputed = w.analyze(&uris[1]).unwrap();
    assert!(!Arc::ptr_eq(&b, &recomputed));
    same(&b, &recomputed);
    let stats = w.cache_statistics();
    assert_eq!((stats.sources, stats.analyses, stats.checks), (2, 2, 4));
    assert_eq!((stats.source_evictions, stats.analysis_evictions), (2, 2));
    assert!(ToolingWorkspace::with_cache_limits(MAX_CACHED_SOURCES + 1, 1).is_err());
    assert!(ToolingWorkspace::with_cache_limits(1, MAX_CACHED_ANALYSES + 1).is_err());
    let mut cold = ToolingWorkspace::with_cache_limits(0, 0).unwrap();
    same(&recomputed, &cold.analyze(&uris[1]).unwrap());
    assert_eq!(
        (
            cold.cache_statistics().sources,
            cold.cache_statistics().analyses
        ),
        (0, 0)
    );
}

#[test]
fn malformed_parse_and_format_failures_are_revision_specific() {
    let f = Fixture::new();
    std::fs::remove_file(f.root.join("rava.toml")).unwrap();
    let mut w = ToolingWorkspace::default();
    w.open(&f.app, 1, "def main(\n").unwrap();
    let a = w.analyze(&f.app).unwrap();
    assert!(!a.successful);
    let error = w.format(&f.app).unwrap_err();
    assert_eq!(error.json(), w.format(&f.app).unwrap_err().json());
    assert!(Arc::ptr_eq(&a, &w.analyze(&f.app).unwrap()));
    w.change(&f.app, 2, "def main() ret Int =\n  return 42\n")
        .unwrap();
    assert!(w.analyze(&f.app).unwrap().successful);
    assert!(w.format(&f.app).is_ok());
}
