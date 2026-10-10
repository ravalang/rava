use super::*;
use crate::configuration_fixture;
use crate::{
    package::{Package, external::MAX_METADATA_BYTES},
    standard::StandardContext,
};
use rava_source::{
    SourceLimit, SourceStore,
    configuration::{BuildProfile, ConfigurationSelection, MAX_CONFIGURATION_BYTES},
};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
const PROJECT: &str = "# café 🌱\r\n[project]\r\nname='capture'\r\nlanguage='0.0.1'\r\nunicode='16.0.0'\r\nmarkdown='commonmark-0.31.2-safe'\r\n[grants]\r\n";
fn layout() -> String {
    format!(
        "{PROJECT}[modules]\nApp='main.rava'\n'App.Layout'='layout.rava'\n[standard]\nmodules=['Rava.String']\n[build]\nschema=1\nfeatures=['compact']\n[[build.configurations]]\nname='standard'\ntarget='{}'\nfeatures=[]\nprofile='development'\n[[build.configurations]]\nname='compact'\ntarget='{}'\nfeatures=['compact']\nprofile='development'\n[build.modules.'App.Layout']\nalternatives=[{{configuration='standard',path='layout.rava'}},{{configuration='compact',path='compact.rava'}}]\n",
        rava_stdlib::TARGET,
        rava_stdlib::TARGET
    )
}
fn selected(name: &str) -> Arc<CheckedConfiguration> {
    Arc::new(
        configuration_fixture::catalog(crate::package::hash)
            .select(
                ConfigurationSelection {
                    root_configuration: Some(name),
                    root_features: if name == "compact" { &["compact"] } else { &[] },
                    target: rava_stdlib::TARGET,
                    profile: BuildProfile::Development,
                },
                MAX_CONFIGURATION_BYTES,
            )
            .unwrap(),
    )
}
fn plain() -> Arc<CheckedConfiguration> {
    Arc::new(configuration_fixture::configuration(crate::package::hash))
}
fn snapshot(name: &str, text: &str) -> SourceSnapshot {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
        .as_ref()
        .clone()
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rava-alternative-capture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn put(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn app(&self) {
        self.put("rava.toml", &layout());
        self.put(
            "main.rava",
            "domain App\nimport App.Layout as Layout\ndef main() ret Int =\n  return 42\n",
        );
        self.put(
            "layout.rava",
            "domain App.Layout\npublic def width() ret Int =\n  return 80\n",
        );
        self.put("compact.rava", "domain App.Layout\n# café 🌱\nimport Rava.String as Strings\npublic def width() ret Int =\n  return 40\n");
    }
    fn capture(&self, name: &str) -> ConfiguredLocalCapture {
        ConfiguredLocalCapture::capture(&self.0.join("rava.toml"), selected(name), 0).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn copies(capture: &ConfiguredLocalCapture) -> Vec<SnapshotNodeInput> {
    capture
        .discovery()
        .nodes()
        .iter()
        .map(|node| SnapshotNodeInput {
            manifest: node.manifest_source().clone(),
            files: node
                .files()
                .iter()
                .map(|file| (file.path().as_str().to_owned(), file.source().clone()))
                .collect(),
            local_edges: capture
                .discovery()
                .edges()
                .iter()
                .filter(|edge| edge.from() == node.id())
                .map(|edge| (edge.alias().as_str().to_owned(), edge.to().number()))
                .collect(),
        })
        .collect()
}
#[test]
fn complete_capture_keeps_selected_views_separate_from_source_identity() {
    let f = Fixture::new();
    f.app();
    let a = f.capture("standard");
    let b = f.capture("compact");
    assert_eq!(a.discovery().nodes()[0].files().len(), 3);
    assert_eq!(a.identities().modules().len(), 2);
    assert_eq!(a.identities().root(), b.identities().root());
    assert_eq!(
        a.identities().nodes()[0].content_bytes(),
        b.identities().nodes()[0].content_bytes()
    );
    assert_eq!(a.identities().standard_requirements(), ["Rava.String"]);
    assert_eq!(
        a.identities()
            .semantic_context()
            .standard_bundle_digest
            .as_ref()
            .unwrap()
            .as_str(),
        rava_stdlib::BUNDLE_DIGEST
    );
    for (capture, expected) in [(&a, "layout.rava"), (&b, "compact.rava")] {
        let selected = capture
            .selected(capture.discovery().nodes()[0].id())
            .unwrap();
        let file = selected
            .files()
            .find(|(domain, _)| *domain == "App.Layout")
            .unwrap()
            .1;
        assert_eq!(file.path().as_str(), expected);
        assert_eq!(
            file.source().file(),
            capture.discovery().nodes()[0]
                .files()
                .iter()
                .find(|other| other.path() == file.path())
                .unwrap()
                .source()
                .file()
        );
    }
    let configuration = selected("compact");
    let captured =
        ConfiguredLocalCapture::capture(&f.0.join("rava.toml"), configuration.clone(), 512)
            .unwrap();
    assert!(Arc::ptr_eq(captured.configuration(), &configuration));
    captured.revalidate(0).unwrap();
    let _ = captured.context();
}
#[test]
fn inactive_bytes_and_complete_table_change_owner_identity() {
    let f = Fixture::new();
    f.app();
    let original = f.capture("standard");
    f.put(
        "compact.rava",
        "domain App.Layout\npublic def width() ret Int =\n  return 41\n",
    );
    let changed = f.capture("standard");
    assert_ne!(original.identities().root(), changed.identities().root());
    f.put("rava.toml", &layout().replace("compact", "dense"));
    f.put(
        "dense.rava",
        "domain App.Layout\npublic def width() ret Int =\n  return 41\n",
    );
    let changed_table = f.capture("standard");
    assert_ne!(
        changed.identities().root(),
        changed_table.identities().root()
    );
}
#[test]
fn no_build_normalized_bytes_are_identical_to_ordinary_capture() {
    let f = Fixture::new();
    f.put(
        "rava.toml",
        &format!("{PROJECT}[modules]\nApp='main.rava'\n"),
    );
    f.put(
        "main.rava",
        "domain App\ndef main() ret Int =\n  return 42\n",
    );
    let configured = ConfiguredLocalCapture::capture(&f.0.join("rava.toml"), plain(), 0).unwrap();
    let ordinary = crate::package::local::capture(&f.0.join("rava.toml")).unwrap();
    let identity = identify_local(&ordinary, configured.context()).unwrap();
    assert_eq!(identity.root(), configured.identities().root());
    assert_eq!(
        identity.nodes()[0].manifest_bytes(),
        configured.identities().nodes()[0].manifest_bytes()
    );
    assert_eq!(
        identity.nodes()[0].content_bytes(),
        configured.identities().nodes()[0].content_bytes()
    );
}
#[test]
fn source_free_capture_retains_complete_originals_after_files_are_removed() {
    let f = Fixture::new();
    f.app();
    let capture = f.capture("compact");
    let inputs = copies(&capture);
    fs::remove_dir_all(&f.0).unwrap();
    let restored = ConfiguredLocalCapture::from_snapshots(
        inputs,
        selected("compact"),
        capture.metadata_bytes(),
    )
    .unwrap();
    assert_eq!(restored.identities().root(), capture.identities().root());
    assert_eq!(
        restored.identities().nodes()[0].content_bytes(),
        capture.identities().nodes()[0].content_bytes()
    );
    for (left, right) in restored.discovery().nodes()[0]
        .files()
        .iter()
        .zip(capture.discovery().nodes()[0].files())
    {
        assert_eq!(
            (
                left.source().file(),
                left.source().revision(),
                left.source().text()
            ),
            (
                right.source().file(),
                right.source().revision(),
                right.source().text()
            )
        );
    }
    let mut missing = copies(&restored);
    missing[0].files.pop();
    let error =
        ConfiguredLocalCapture::from_snapshots(missing, selected("compact"), 0).unwrap_err();
    assert!(!error.sources.is_empty());
    assert!(error.diagnostics[0].labels.iter().all(|label| {
        error
            .sources
            .iter()
            .any(|source| source.slice(label.span).is_ok())
    }));
}
#[test]
fn canonical_build_order_ignores_original_table_and_alternative_order() {
    let f = Fixture::new();
    f.app();
    let first = f.capture("standard");
    let mut manifest: toml::Value = layout().parse().unwrap();
    manifest["build"]["configurations"]
        .as_array_mut()
        .unwrap()
        .reverse();
    manifest["build"]["modules"]["App.Layout"]["alternatives"]
        .as_array_mut()
        .unwrap()
        .reverse();
    f.put("rava.toml", &toml::to_string(&manifest).unwrap());
    let second = f.capture("standard");
    assert_eq!(first.identities().root(), second.identities().root());
    assert_ne!(
        first.discovery().nodes()[0].input_digest(),
        second.discovery().nodes()[0].input_digest()
    );
    let value: serde_json::Value =
        serde_json::from_slice(first.identities().nodes()[0].manifest_bytes()).unwrap();
    assert_eq!(
        value["value"]["build"]["configurations"][0]["name"],
        "compact"
    );
    assert_eq!(
        value["value"]["build"]["modules"][0]["domain"],
        "App.Layout"
    );
}
#[test]
fn equal_dependency_copies_share_instances_and_select_feature_free_rows() {
    let f = Fixture::new();
    f.app();
    let dependency = format!(
        "{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='library.rava'\n[build]\nschema=1\nfeatures=[]\n[[build.configurations]]\nname='mac'\ntarget='aarch64-apple-darwin'\nfeatures=[]\nprofile='development'\n[[build.configurations]]\nname='linux'\ntarget='aarch64-unknown-linux-gnu'\nfeatures=[]\nprofile='development'\n[build.modules.Library]\nalternatives=[{{configuration='mac',path='library.rava'}},{{configuration='linux',path='linux.rava'}}]\n"
    );
    for directory in ["left", "right"] {
        f.put(&format!("{directory}/rava.toml"), &dependency);
        for path in ["library.rava", "linux.rava"] {
            f.put(
                &format!("{directory}/{path}"),
                "domain Library\npublic def answer() ret Int =\n  return 21\n",
            );
        }
    }
    f.put("rava.toml", &format!("{}\n[dependencies.Left]\npath='left/rava.toml'\n[dependencies.Right]\npath='right/rava.toml'\n", layout()));
    let capture = f.capture("compact");
    assert_eq!(capture.identities().instances().len(), 2);
    assert_eq!(capture.discovery().nodes().len(), 3);
    assert_eq!(capture.identities().modules().len(), 3);
    let expected = if rava_stdlib::TARGET == "aarch64-apple-darwin" {
        "library.rava"
    } else {
        "linux.rava"
    };
    assert_eq!(
        capture
            .selected(capture.discovery().nodes()[1].id())
            .unwrap()
            .files()
            .next()
            .unwrap()
            .1
            .path()
            .as_str(),
        expected
    );
}
#[test]
fn inactive_file_failures_keep_original_alternative_spans() {
    let f = Fixture::new();
    f.app();
    fs::remove_file(f.0.join("compact.rava")).unwrap();
    let error = ConfiguredLocalCapture::capture(&f.0.join("rava.toml"), selected("standard"), 0)
        .unwrap_err();
    let at = error.diagnostics[0]
        .labels
        .iter()
        .find(|label| label.primary)
        .unwrap()
        .span;
    let source = error
        .sources
        .iter()
        .find(|source| source.slice(at).is_ok())
        .unwrap();
    assert_eq!(source.slice(at).unwrap().trim_matches('\''), "compact.rava");
    assert!(source.text().starts_with("# café 🌱\r\n"));
}
#[cfg(unix)]
#[test]
fn inactive_symlink_and_filesystem_aliases_are_rejected() {
    use std::os::unix::fs::symlink;
    for hard in [false, true] {
        let f = Fixture::new();
        f.app();
        fs::remove_file(f.0.join("compact.rava")).unwrap();
        if hard {
            fs::hard_link(f.0.join("layout.rava"), f.0.join("compact.rava")).unwrap();
        } else {
            symlink("layout.rava", f.0.join("compact.rava")).unwrap();
        }
        assert!(
            ConfiguredLocalCapture::capture(&f.0.join("rava.toml"), selected("standard"), 0)
                .is_err()
        );
    }
}
#[test]
fn inactive_file_and_manifest_replacement_invalidate_complete_capture() {
    let f = Fixture::new();
    f.app();
    let capture = f.capture("standard");
    f.put("replacement.rava", "domain App.Layout\n");
    fs::rename(f.0.join("replacement.rava"), f.0.join("compact.rava")).unwrap();
    assert!(capture.revalidate(0).is_err());
    let current = f.capture("standard");
    f.put("replacement.toml", &layout());
    fs::rename(f.0.join("replacement.toml"), f.0.join("rava.toml")).unwrap();
    assert!(current.revalidate(0).is_err());
}
#[test]
fn unconfigured_routes_and_incomplete_standard_inputs_require_admission() {
    let f = Fixture::new();
    f.app();
    let path = f.0.join("rava.toml");
    let context = StandardContext::from_root(f.0.join("standard"));
    let overlays = BTreeMap::new();
    assert!(crate::package::local::capture(&path).is_err());
    assert!(Package::load(&path).is_err());
    assert!(Package::load_with_context(&path, &context).is_err());
    assert!(Package::load_with_overlays(&path, &overlays).is_err());
    assert!(Package::load_with_overlays_and_context(&path, &overlays, &context).is_err());
    assert!(Package::load_for_editor(&path, &overlays).is_err());
    assert!(Package::load_for_editor_with_context(&path, &overlays, &context).is_err());
    let mut parser = |source: Arc<SourceSnapshot>| {
        let parsed = rava_syntax::parse_recovering(&source);
        (source, parsed)
    };
    assert!(Package::load_for_editor_with(&path, &overlays, &mut parser).is_err());
    assert!(
        Package::load_for_editor_with_parser_and_context(&path, &overlays, &context, &mut parser)
            .is_err()
    );
    assert!(Package::capture_configured(&path, plain(), &context, 0).is_err());
    assert!(Package::capture_configured(&path, selected("standard"), &context, 0).is_err());
    let capture = f.capture("standard");
    assert!(Package::from_immutable_inputs(copies(&capture), vec![], plain(), 0).is_err());
    assert!(
        Package::from_immutable_inputs(copies(&capture), vec![], selected("standard"), 0).is_err()
    );
}
#[test]
fn explicit_row_and_foreign_configuration_fail_before_source_open() {
    let f = Fixture::new();
    f.app();
    assert!(ConfiguredLocalCapture::capture(&f.0.join("rava.toml"), plain(), 0).is_err());
    assert!(
        ConfiguredLocalCapture::capture(&f.0.join("rava.toml"), selected("missing"), 0).is_err()
    );
    let mut compiler: serde_json::Value =
        serde_json::from_slice(rava_stdlib::COMPILER_IDENTITY_BYTES).unwrap();
    compiler["sources"][0]["sha256"] = serde_json::Value::String("0".repeat(64));
    let compiler = rava_source::canonical::encode(&compiler, 16 * 1024 * 1024).unwrap();
    let catalog = configuration_fixture::catalog_with_compiler(crate::package::hash, &compiler);
    let foreign = Arc::new(
        catalog
            .select(
                ConfigurationSelection {
                    root_configuration: Some("standard"),
                    root_features: &[],
                    target: rava_stdlib::TARGET,
                    profile: BuildProfile::Development,
                },
                MAX_CONFIGURATION_BYTES,
            )
            .unwrap(),
    );
    let error =
        ConfiguredLocalCapture::capture(Path::new("/absent/configured/rava.toml"), foreign, 0)
            .unwrap_err();
    assert!(format!("{:?}", error.diagnostics).contains("different compiler"));
}
#[test]
fn graph_source_union_counts_distinct_instances_and_inactive_files() {
    fn node(count: usize, root: bool) -> SnapshotNodeInput {
        let mut manifest = PROJECT.to_owned();
        if !root {
            manifest.push_str("[package]\nname='many'\nversion='1.0.0'\nexports=['M0']\n");
        }
        manifest.push_str("[modules]\n");
        let mut files = Vec::new();
        for i in 0..count {
            let path = format!("{i}.rava");
            manifest.push_str(&format!("M{i}='{path}'\n"));
            files.push((path.clone(), snapshot(&path, &format!("domain M{i}\n"))));
        }
        if root {
            manifest.push_str("[dependencies.Child]\npath='child/rava.toml'\n");
        }
        SnapshotNodeInput {
            manifest: snapshot("rava.toml", &manifest),
            files,
            local_edges: if root {
                vec![("Child".into(), 1)]
            } else {
                vec![]
            },
        }
    }
    let capture =
        ConfiguredLocalCapture::from_snapshots(vec![node(128, true), node(128, false)], plain(), 0)
            .unwrap();
    assert_eq!(capture.identities().modules().len(), 256);
    let mut dependency = node(128, false);
    let mut manifest = dependency.manifest.text().to_owned();
    manifest.push_str("[build]\nschema=1\nfeatures=[]\n[[build.configurations]]\nname='mac'\ntarget='aarch64-apple-darwin'\nfeatures=[]\nprofile='development'\n[[build.configurations]]\nname='linux'\ntarget='aarch64-unknown-linux-gnu'\nfeatures=[]\nprofile='development'\n[build.modules.M0]\nalternatives=[{configuration='mac',path='0.rava'},{configuration='linux',path='alternate.rava'}]\n");
    dependency.manifest = snapshot("rava.toml", &manifest);
    dependency.files.push((
        "alternate.rava".into(),
        snapshot("alternate.rava", "domain M0\n"),
    ));
    let error =
        ConfiguredLocalCapture::from_snapshots(vec![node(128, true), dependency], plain(), 0)
            .unwrap_err();
    assert_eq!(error.diagnostics[0].code, "E_LIMIT");
}
#[test]
fn shared_metadata_exact_peak_and_one_byte_short_include_every_phase() {
    let f = Fixture::new();
    f.app();
    let original = f.capture("standard");
    let attempt = |retained| {
        ConfiguredLocalCapture::from_snapshots(copies(&original), selected("standard"), retained)
    };
    let base = attempt(0).unwrap();
    assert!(base.metadata_bytes() < MAX_METADATA_BYTES);
    let mut low = 0;
    let mut high = MAX_METADATA_BYTES;
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        if attempt(mid).is_ok() {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    let exact = attempt(low).unwrap();
    assert_eq!(exact.metadata_bytes() - low, base.metadata_bytes());
    assert_eq!(attempt(low + 1).unwrap_err().diagnostics[0].code, "E_LIMIT");
    assert_eq!(
        attempt(usize::MAX).unwrap_err().diagnostics[0].code,
        "E_LIMIT"
    );
    assert_eq!(
        attempt(4096).unwrap().metadata_bytes(),
        base.metadata_bytes() + 4096
    );
}

#[test]
fn source_arena_admits_sixteen_mib_and_rejects_the_next_original_byte() {
    let large = " ".repeat(crate::package::MAX_PACKAGE_BYTES);
    let input = |tail: &str| {
        vec![SnapshotNodeInput {
            manifest: snapshot(
                "rava.toml",
                &format!("{PROJECT}[modules]\nFirst='first.rava'\nSecond='second.rava'\n"),
            ),
            files: vec![
                ("first.rava".into(), snapshot("first.rava", &large)),
                ("second.rava".into(), snapshot("second.rava", tail)),
            ],
            local_edges: vec![],
        }]
    };
    let exact = ConfiguredLocalCapture::from_snapshots(input(""), plain(), 0).unwrap();
    assert_eq!(
        exact.discovery().source_bytes(),
        crate::package::MAX_PACKAGE_BYTES
    );
    let error = ConfiguredLocalCapture::from_snapshots(input(" "), plain(), 0).unwrap_err();
    assert_eq!(error.diagnostics[0].code, "E_LIMIT");
}

#[test]
fn reused_alternative_path_retains_one_original_and_selection_borrows_it() {
    let f = Fixture::new();
    f.app();
    f.put(
        "rava.toml",
        &layout().replace("compact.rava", "layout.rava"),
    );
    let capture = f.capture("compact");
    assert_eq!(capture.discovery().nodes()[0].files().len(), 2);
    let restored =
        ConfiguredLocalCapture::from_snapshots(copies(&capture), selected("standard"), 0).unwrap();
    assert_eq!(capture.identities().root(), restored.identities().root());
    let first = capture
        .selected(capture.discovery().nodes()[0].id())
        .unwrap();
    let other = restored
        .selected(restored.discovery().nodes()[0].id())
        .unwrap();
    assert_eq!(
        first
            .files()
            .find(|(d, _)| *d == "App.Layout")
            .unwrap()
            .1
            .source()
            .file(),
        other
            .files()
            .find(|(d, _)| *d == "App.Layout")
            .unwrap()
            .1
            .source()
            .file()
    );
}

#[test]
fn preflight_failures_preserve_the_original_manifest_after_releasing_owned_rows() {
    fn original(error: &PackageError, expected: &SourceSnapshot) {
        assert_eq!(error.diagnostics[0].code, "E_LIMIT");
        assert_eq!(error.sources.len(), 1);
        assert_eq!(error.sources[0].file(), expected.file());
        assert_eq!(error.sources[0].revision(), expected.revision());
        assert_eq!(error.sources[0].text(), expected.text());
        assert!(!error.diagnostics[0].labels.is_empty());
        for label in &error.diagnostics[0].labels {
            assert!(error.sources[0].slice(label.span).is_ok());
        }
    }
    let f = Fixture::new();
    f.app();
    let captured = f.capture("standard");
    let input = copies(&captured);
    let expected = input[0].manifest.clone();
    let configuration = selected("standard");
    let pending = super::super::snapshots::pending_storage(&input, input.capacity());
    let (admission, _) = ConfiguredLocalCapture::admission(&configuration, pending).unwrap();
    let retained = MAX_METADATA_BYTES - admission.used();
    original(
        &ConfiguredLocalCapture::from_snapshots(input, configuration, retained).unwrap_err(),
        &expected,
    );
    for remaining in [0, size_of::<Arc<SourceSnapshot>>()] {
        let configuration = selected("standard");
        let (budget, context) = ConfiguredLocalCapture::admission(&configuration, 0).unwrap();
        let mut discovery = discovery::capture_mode(
            &f.0.join("rava.toml"),
            budget.used(),
            CaptureMode::Configured(&configuration),
        )
        .unwrap();
        let expected = discovery.nodes()[0].manifest_source().clone();
        // A caller keeps the remaining allowance live at this preflight seam.
        discovery.metadata_bytes = MAX_METADATA_BYTES - remaining;
        original(
            &ConfiguredLocalCapture::finish(configuration, context, discovery).unwrap_err(),
            &expected,
        );
    }
}

#[test]
fn captured_build_preimages_admit_through_the_shared_complete_reader() {
    use rava_source::package_identity::{
        CheckedInstanceGraph, CompleteContentGraph, InstanceContent,
    };
    let fixture = Fixture::new();
    fixture.app();
    let captured = fixture.capture("compact");
    let identities = captured.identities();
    let graph = CheckedInstanceGraph::admit(
        identities.root().clone(),
        identities.instances().to_vec(),
        identities.modules().to_vec(),
    )
    .unwrap();
    let mut contents: Vec<_> = identities
        .nodes()
        .iter()
        .map(|node| InstanceContent::Local {
            instance: node.instance_digest().clone(),
            canonical_content: node.content_bytes().to_vec(),
        })
        .collect();
    contents.sort_by(|a, b| a.instance().cmp(b.instance()));
    let complete =
        CompleteContentGraph::admit_with_metadata_limit(&graph, contents, MAX_METADATA_BYTES)
            .unwrap();
    assert_eq!(complete.sources().len(), 3);
    assert_eq!(complete.modules(), identities.modules());
    let selected = complete
        .select(captured.configuration(), MAX_METADATA_BYTES)
        .unwrap();
    assert_eq!(selected.row_name(graph.root()), Some("compact"));
    for row in selected.sources() {
        let original = captured
            .selected(captured.discovery().nodes()[0].id())
            .unwrap();
        let (_, file) = original
            .files()
            .find(|(domain, _)| *domain == row.module().domain)
            .unwrap();
        assert_eq!(row.path(), file.path().as_str());
        assert_eq!(row.length(), file.source().text().len() as u64);
        assert_eq!(
            row.digest().as_str(),
            crate::package::hash(file.source().text().as_bytes())
        );
    }
}

#[path = "selected_tests.rs"]
mod selected_tests;

#[path = "activation_tests.rs"]
mod activation_tests;
