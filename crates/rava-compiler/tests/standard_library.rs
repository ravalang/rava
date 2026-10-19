//! Design 56 admission, immutable source ownership and relocatable identities.
use rava_compiler::{
    package::{ModuleOrigin, Package, manifest::Manifest},
    standard::{MAX_CATALOG_BYTES, StandardContext},
};
use rava_source::{Diagnostic, SourceLimit, SourceSnapshot, SourceStore};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

const HEADER: &str = "# café 🌱\r\n[project]\r\nname='standard-tests'\r\nlanguage='0.0.1'\r\nunicode='16.0.0'\r\nmarkdown='commonmark-0.31.2-safe'\r\n[grants]\r\n";
const SELECTED: &str = "[standard]\r\nmodules=['Rava.String']\r\n";
const MAIN: &str = "domain App\nimport Rava.String as Strings\ndef main() ret Nat =\n  return call Strings.grapheme count(of: \"é\")\n";

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-standard-inputs-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn bundle(&self, name: &str) -> StandardContext {
        let root = self.0.join(name);
        rava_stdlib::write_payload(&root).unwrap();
        StandardContext::from_root(root)
    }
    fn package(&self, files: &[(&str, &str, &str)], standard: &str) -> PathBuf {
        let root = self.0.join("project");
        fs::create_dir(&root).unwrap();
        let mut manifest = format!("{HEADER}{standard}[modules]\r\n");
        for (domain, path, source) in files {
            manifest.push_str(&format!("'{domain}'='{path}'\r\n"));
            fs::write(root.join(path), source).unwrap();
        }
        let path = root.join("rava.toml");
        fs::write(&path, manifest).unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn source(path: impl AsRef<Path>, text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add(
            path.as_ref().to_string_lossy(),
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap()
}
fn selected() -> Vec<String> {
    vec!["Rava.String".into()]
}
fn output(package: &Package) -> String {
    let program = package.compile(None).unwrap_or_else(|e| panic!("{e:#?}"));
    rava_reference::execute(&program, Default::default())
        .unwrap()
        .output
}
fn sliced<'a>(source: &'a SourceSnapshot, error: &Diagnostic) -> Vec<&'a str> {
    error
        .labels
        .iter()
        .map(|label| source.slice(label.span).unwrap())
        .collect()
}

#[test]
fn admission_errors_keep_original_entry_spans_and_duplicate_origins() {
    for (section, entry) in [
        ("[standard]\nmodules='Rava.String'\n", "'Rava.String'"),
        ("[standard]\nmodules=[42]\n", "42"),
        ("[standard]\nmodules=['Rava.Unknown']\n", "'Rava.Unknown'"),
        ("[standard]\nmodules=['rava.string']\n", "'rava.string'"),
        ("[standard]\nmodules=[]\nextra=true\n", "extra"),
    ] {
        let input = source("rava.toml", &format!("{HEADER}{section}"));
        let error = Manifest::parse(&input).unwrap_err();
        assert_eq!(error.code, "E_MANIFEST");
        assert!(
            sliced(&input, &error).contains(&entry),
            "{section}: {error:#?}"
        );
    }
    let input = source(
        "rava.toml",
        &format!("{HEADER}[standard]\nmodules=['Rava.String', \"Rava.String\"]\n"),
    );
    let error = Manifest::parse(&input).unwrap_err();
    assert_eq!(sliced(&input, &error), ["\"Rava.String\"", "'Rava.String'"]);
    for section in ["[standard]\n", "standard=true\n"] {
        let text = if section.starts_with('[') {
            format!("{HEADER}{section}")
        } else {
            format!("{section}{HEADER}")
        };
        assert_eq!(
            Manifest::parse(&source("rava.toml", &text))
                .unwrap_err()
                .code,
            "E_MANIFEST"
        );
    }
    let too_many = format!(
        "{HEADER}[standard]\nmodules=[{}]\n",
        vec!["'Rava.String'"; 65].join(",")
    );
    let error = Manifest::parse(&source("rava.toml", &too_many)).unwrap_err();
    assert!(error.message.contains("64"), "{error:#?}");
}

#[test]
fn unused_context_is_lazy_and_project_catalog_names_keep_project_ownership() {
    for standard in ["", "[standard]\nmodules=[]\n"] {
        let f = Fixture::new();
        let path = f.package(&[("Rava.String", "string.rava", "domain Rava.String\npublic def value() ret Nat =\n  return 7\n"), ("App", "app.rava", "domain App\nimport Rava.String as Strings\ndef main() ret Nat =\n  return call Strings.value()\n")], standard);
        for root in [
            PathBuf::new(),
            PathBuf::from("relative"),
            f.0.join("absent"),
        ] {
            let package =
                Package::load_with_context(&path, &StandardContext::from_root(root)).unwrap();
            assert_eq!(output(&package), "7\n");
            assert!(package.standard_identity().is_none());
            assert!(package.modules.values().all(|unit| unit.is_project()));
        }
    }
    let plain = source("standalone.rava", "def main() ret Nat =\n  return 7\n");
    assert!(
        rava_compiler::compile_with_context(&plain, &StandardContext::from_root("relative"))
            .is_ok()
    );
}

#[test]
fn selected_context_reports_invalid_roots_and_catalog_failures() {
    let f = Fixture::new();
    for root in [
        PathBuf::new(),
        PathBuf::from("relative"),
        f.0.join("absent"),
    ] {
        let error = StandardContext::from_root(root)
            .load(&selected(), None)
            .unwrap_err();
        assert_eq!(error.code, "E_STANDARD_LIBRARY");
    }
    let context = f.bundle("library");
    let catalog = context.selected_root().unwrap().join("catalog.json");
    for bytes in [
        b"{}".to_vec(),
        b"not JSON".to_vec(),
        vec![b' '; MAX_CATALOG_BYTES + 1],
        rava_stdlib::CATALOG_BYTES
            .iter()
            .copied()
            .chain([b' '])
            .collect(),
    ] {
        fs::write(&catalog, bytes).unwrap();
        assert_eq!(
            context.load(&selected(), None).unwrap_err().code,
            "E_STANDARD_LIBRARY"
        );
    }
    fs::remove_file(catalog).unwrap();
    assert!(context.load(&selected(), None).is_err());
}

#[test]
fn standard_library_guidance_preserves_import_and_installation_evidence() {
    use rava_source::diagnostic::{FactValue, Reason};
    let f = Fixture::new();
    let context = f.bundle("library");
    let root = context.selected_root().unwrap();
    let entry = source(f.0.join("app.rava"), MAIN);
    let manifest = f.package(&[("App", "app.rava", MAIN)], SELECTED);
    for relative in ["catalog.json", "Rava/String.rava"] {
        let path = root.join(relative);
        let original = fs::read(&path).unwrap();
        for remove in [false, true] {
            if remove {
                fs::remove_file(&path).unwrap();
            } else {
                fs::write(&path, b"tampered").unwrap();
            }
            let errors = rava_compiler::compile_with_context(&entry, &context).unwrap_err();
            let error = errors
                .diagnostics
                .iter()
                .find(|d| d.code == "E_STANDARD_LIBRARY")
                .unwrap();
            let at = error.labels.iter().find(|l| l.primary).unwrap().span;
            assert_eq!(entry.slice(at).unwrap(), "Rava.String");
            assert!(errors.sources.iter().any(|s| s.slice(at).is_ok()));
            let explanation = error.explanation.as_ref().unwrap();
            assert_eq!(explanation.reason, Reason::ModulePath);
            assert!(explanation.validate().is_ok());
            assert!(explanation.facts.iter().any(|f| matches!(&f.value, FactValue::Source { name, .. } if name == &root.display().to_string())));
            let help = error.notes.join("\n");
            assert!(help.contains("shipped with this compiler"), "{help}");
            assert!(help.contains("RAVA_STANDARD_LIBRARY"), "{help}");
            assert!(!help.contains("[modules]"), "{help}");
            let package_errors = Package::load_with_context(&manifest, &context).unwrap_err();
            let package_error = package_errors
                .diagnostics
                .iter()
                .find(|d| d.code == "E_STANDARD_LIBRARY")
                .unwrap();
            let at = package_error
                .labels
                .iter()
                .find(|l| l.primary)
                .unwrap()
                .span;
            assert_eq!(
                package_errors.sources[0].slice(at).unwrap(),
                "['Rava.String']"
            );
            fs::write(&path, &original).unwrap();
        }
    }
}

#[test]
fn environment_selection_is_captured_and_explicit_embedding_ignores_it() {
    let f = Fixture::new();
    let context = f.bundle("library");
    for root in [
        "",
        "relative",
        context.selected_root().unwrap().to_str().unwrap(),
    ] {
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "context_selection_child", "--nocapture"])
            .env("RAVA_STANDARD_LIBRARY", root)
            .env(
                "RAVA_STANDARD_CONTEXT_TEST_ROOT",
                context.selected_root().unwrap(),
            )
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
    }
    let result = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "context_selection_child", "--nocapture"])
        .env_remove("RAVA_STANDARD_LIBRARY")
        .env(
            "RAVA_STANDARD_CONTEXT_TEST_ROOT",
            context.selected_root().unwrap(),
        )
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
}

#[test]
fn context_selection_child() {
    let Some(root) = std::env::var_os("RAVA_STANDARD_CONTEXT_TEST_ROOT") else {
        return;
    };
    let captured = StandardContext::capture();
    match std::env::var_os("RAVA_STANDARD_LIBRARY") {
        Some(selected_root) => {
            assert_eq!(captured.selected_root(), Some(Path::new(&selected_root)));
            if selected_root.is_empty() || !Path::new(&selected_root).is_absolute() {
                assert!(captured.load(&selected(), None).is_err());
            } else {
                assert!(captured.load(&selected(), None).is_ok());
            }
        }
        None => {
            let executable = fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
            assert_eq!(
                captured.selected_root(),
                Some(
                    executable
                        .parent()
                        .unwrap()
                        .parent()
                        .unwrap()
                        .join("share/rava/stdlib")
                        .as_path()
                )
            );
        }
    }
    assert!(
        StandardContext::from_root(root)
            .load(&selected(), None)
            .is_ok()
    );
}

#[test]
fn snapshots_survive_tampering_and_new_requests_revalidate() {
    let f = Fixture::new();
    let context = f.bundle("library");
    let path = f.package(&[("App", "app.rava", MAIN)], SELECTED);
    let package = Package::load_with_context(&path, &context).unwrap();
    let standard = &package.modules[&rava_source::identity::ModuleIdentity::Standard {
        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
        domain: "Rava.String".into(),
    }];
    let original = standard.source.text().to_string();
    let installed = Path::new(standard.source.name());
    fs::write(installed, "tampered").unwrap();
    assert_eq!(standard.source.text(), original);
    assert_eq!(output(&package), "1\n");
    assert!(Package::load_with_context(&path, &context).is_err());
    fs::remove_file(installed).unwrap();
    assert!(context.load(&selected(), None).is_err());
    assert_eq!(standard.source.text(), original);
}

#[test]
fn missing_admission_and_collisions_explain_the_original_entries() {
    let f = Fixture::new();
    let context = f.bundle("library");
    let path = f.package(&[("App", "app.rava", MAIN)], "");
    let error = Package::load_with_context(&path, &context).unwrap_err();
    assert_eq!(error.diagnostics[0].code, "E_IMPORT");
    // The proposal shows the manifest edit and carries it for an editor's quick fix.
    let proposal = &error.diagnostics[0].explanation.as_ref().unwrap().proposals[0];
    assert!(proposal.message.contains("to [standard] in rava.toml"));
    assert!(
        proposal
            .preview
            .starts_with("[standard]\nmodules = [\"Rava.String\"]")
    );
    assert_eq!(proposal.edits.len(), 1);
    assert!(proposal.edits[0].replacement.contains("[standard]"));
    for domain in ["Rava.String", "Rava.STRING"] {
        let f = Fixture::new();
        let path = f.package(
            &[(domain, "custom.rava", &format!("domain {domain}\n"))],
            SELECTED,
        );
        let error = Package::load_with_context(&path, &context).unwrap_err();
        assert_eq!(error.diagnostics[0].code, "E_MODULE_PATH");
        let manifest = &error.sources[0];
        assert_eq!(
            sliced(manifest, &error.diagnostics[0]),
            ["'Rava.String'", &format!("'{domain}'")]
        );
    }
}

#[test]
fn standalone_and_package_imports_share_standard_origins_and_alias_identity() {
    let f = Fixture::new();
    let context = f.bundle("library");
    let path = f.package(&[("App", "app.rava", MAIN)], SELECTED);
    let package = Package::load_with_context(&path, &context).unwrap();
    assert_eq!(output(&package), "1\n");
    let standalone = Package::standalone_with_context(
        source(f.0.join("main.rava"), &MAIN.replace("domain App\n", "")),
        &context,
    )
    .unwrap();
    assert_eq!(output(&standalone), "1\n");
    assert_eq!(
        standalone.modules[&rava_source::identity::ModuleIdentity::Standard {
            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
            domain: "Rava.String".into()
        }]
            .origin(),
        package.modules[&rava_source::identity::ModuleIdentity::Standard {
            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
            domain: "Rava.String".into()
        }]
            .origin()
    );
    assert!(
        matches!(package.modules[&rava_source::identity::ModuleIdentity::Standard { bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(), domain: "Rava.String".into() }].origin(), ModuleOrigin::Standard { bundle_digest, domain, source_digest } if bundle_digest == rava_stdlib::BUNDLE_DIGEST && domain == "Rava.String" && source_digest.len() == 64)
    );
    let aliases = source(
        f.0.join("aliases.rava"),
        "import Rava.String as Left\nimport Rava.String as Right\ndef convert(value of Left.ScalarRange) ret Right.ScalarRange =\n  return value\ndef main() ret Nat =\n  return call Left.scalar count(of: \"é\")\n",
    );
    let aliases = Package::standalone_with_context(aliases, &context).unwrap();
    assert_eq!(output(&aliases), "1\n");
    let nonstandard = source(
        "main.rava",
        "import Other as Other\ndef main() ret Nat =\n  return 0\n",
    );
    assert_eq!(
        Package::standalone_with_context(nonstandard, &context)
            .unwrap_err()
            .diagnostics[0]
            .code,
        "E_IMPORT"
    );
}

#[test]
fn public_interfaces_retain_standard_and_reachable_type_origins() {
    let f = Fixture::new();
    let context = f.bundle("library");
    let text = format!(
        "{MAIN}\npublic type Local has\n  value of Strings.ScalarRange\npublic def preserve(value of Strings.ScalarRange) ret Strings.ScalarRange =\n  return value\n"
    );
    let path = f.package(&[("App", "app.rava", &text)], SELECTED);
    let package = Package::load_with_context(&path, &context).unwrap();
    let program = package.compile(None).unwrap();
    let interfaces = package.interfaces(&program).unwrap();
    let origin = &interfaces[&rava_source::identity::ModuleIdentity::Standard {
        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
        domain: "Rava.String".into(),
    }]["origin"];
    assert_eq!(origin["kind"], "standard");
    assert_eq!(origin["bundle_digest"], rava_stdlib::BUNDLE_DIGEST);
    assert_eq!(
        interfaces[&rava_source::identity::ModuleIdentity::Project {
            domain: "App".into()
        }]["reachable_layouts"]["Rava.String.ScalarRange"]["origin"],
        *origin
    );
    assert!(
        interfaces[&rava_source::identity::ModuleIdentity::Project {
            domain: "App".into()
        }]
            .get("origin")
            .is_none()
    );
    let scalar = interfaces[&rava_source::identity::ModuleIdentity::Project {
        domain: "App".into(),
    }]["concepts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["declaration"]["name"] == json!(["ScalarRange"]))
        .unwrap();
    assert_eq!(scalar["declaration"]["module"]["origin"], "standard");
    assert_eq!(scalar["declaration"]["module"]["domain"], "Rava.String");
    assert_eq!(
        scalar["declaration"]["module"]["bundle_digest"],
        rava_stdlib::BUNDLE_DIGEST
    );
    let order = interfaces[&rava_source::identity::ModuleIdentity::Project {
        domain: "App".into(),
    }]["concepts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            rava_compiler::metadata::canonical_json(
                &row["declaration"],
                rava_compiler::metadata::MAX_EXPORT_BYTES,
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    assert!(order.windows(2).all(|rows| rows[0] < rows[1]));
    assert_eq!(
        interfaces[&rava_source::identity::ModuleIdentity::Standard {
            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
            domain: "Rava.String".into()
        }]["declarations"]
            .as_object()
            .unwrap()
            .values()
            .filter(|d| d["kind"] == "function")
            .count(),
        46
    );
}

#[test]
fn nested_project_domains_keep_their_own_layout_ownership() {
    let f = Fixture::new();
    let context = f.bundle("library");
    let app = "domain App\nimport Rava.String as Strings\nimport Rava.String.Extra as Extra\npublic def preserve(value of Extra.Sample) ret Extra.Sample =\n  return value\ndef main() ret Nat =\n  return call Strings.scalar count(of: \"é\")\n";
    let extra = "domain Rava.String.Extra\npublic type Sample has\n  count of Nat\n";
    let path = f.package(
        &[
            ("App", "app.rava", app),
            ("Rava.String.Extra", "extra.rava", extra),
        ],
        SELECTED,
    );
    let package = Package::load_with_context(&path, &context).unwrap();
    let interfaces = package.interfaces(&package.compile(None).unwrap()).unwrap();
    assert!(
        package.modules[&rava_source::identity::ModuleIdentity::Project {
            domain: "Rava.String.Extra".into()
        }]
            .is_project()
    );
    assert!(
        interfaces[&rava_source::identity::ModuleIdentity::Project {
            domain: "Rava.String.Extra".into()
        }]
            .get("origin")
            .is_none()
    );
    let layout = &interfaces[&rava_source::identity::ModuleIdentity::Project {
        domain: "App".into(),
    }]["reachable_layouts"]["Rava.String.Extra.Sample"];
    assert_eq!(layout["kind"], "record");
    assert!(layout.get("origin").is_none());
}

#[test]
fn admitted_unused_library_is_checked_and_overlays_cannot_replace_it() {
    let f = Fixture::new();
    let context = f.bundle("library");
    let path = f.package(
        &[(
            "App",
            "app.rava",
            "domain App\ndef main() ret Nat =\n  return 3\n",
        )],
        SELECTED,
    );
    let installed =
        fs::canonicalize(context.selected_root().unwrap().join("Rava/String.rava")).unwrap();
    let overlay = source(&installed, "domain Rava.String\nthis is invalid\n");
    let package = Package::load_with_overlays_and_context(
        &path,
        &BTreeMap::from([(installed, overlay)]),
        &context,
    )
    .unwrap();
    assert_eq!(output(&package), "3\n");
    assert!(
        package
            .modules
            .contains_key(&rava_source::identity::ModuleIdentity::Standard {
                bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                domain: "Rava.String".into()
            })
    );
    assert!(
        package.modules[&rava_source::identity::ModuleIdentity::Standard {
            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
            domain: "Rava.String".into()
        }]
            .source
            .text()
            .contains("_rava_string_grapheme_count")
    );
}

#[test]
fn schema_two_locks_relocate_and_only_explicit_publication_changes_bytes() {
    let f = Fixture::new();
    let left = f.bundle("left");
    let right = f.bundle("right");
    let path = f.package(&[("App", "app.rava", MAIN)], SELECTED);
    let package = Package::load_with_context(&path, &left).unwrap();
    let lock = package.lock_data(&package.compile(None).unwrap()).unwrap();
    assert_eq!(lock["lock_version"], 2);
    assert_eq!(lock["standard"]["selected"], json!(["Rava.String"]));
    assert_eq!(lock["modules"]["Rava.String"]["path"], "Rava/String.rava");
    assert_eq!(lock["modules"]["Rava.String"]["origin"], "standard");
    assert!(!lock.to_string().contains(f.0.to_str().unwrap()));
    let relocated = Package::load_with_context(&path, &right).unwrap();
    assert_eq!(
        relocated
            .lock_data(&relocated.compile(None).unwrap())
            .unwrap(),
        lock
    );
    let lock_path = path.with_file_name("rava.lock");
    assert!(!lock_path.exists());
    package.check_lock(&lock, false).unwrap();
    assert!(!lock_path.exists());
    package.write_lock(&lock).unwrap();
    let original = fs::read(&lock_path).unwrap();
    relocated.check_lock(&lock, true).unwrap();
    let mut changed = lock.clone();
    changed["standard"]["bundle_digest"] = json!("different");
    assert_eq!(
        relocated.check_lock(&changed, true).unwrap_err().code,
        "E_LOCK_STALE"
    );
    assert_eq!(fs::read(&lock_path).unwrap(), original);
    let mut unknown = lock;
    unknown["lock_version"] = json!(99);
    fs::write(&lock_path, serde_json::to_vec(&unknown).unwrap()).unwrap();
    assert_eq!(
        relocated.check_lock(&changed, true).unwrap_err().code,
        "E_LOCK"
    );
}

#[test]
fn lock_publication_rechecks_standard_and_project_sources() {
    for standard in [true, false] {
        let f = Fixture::new();
        let context = f.bundle("library");
        let path = f.package(&[("App", "app.rava", MAIN)], SELECTED);
        let package = Package::load_with_context(&path, &context).unwrap();
        let lock = package.lock_data(&package.compile(None).unwrap()).unwrap();
        package.write_lock(&lock).unwrap();
        let lock_path = path.with_file_name("rava.lock");
        let original = fs::read(&lock_path).unwrap();
        let target = if standard {
            context.selected_root().unwrap().join("Rava/String.rava")
        } else {
            path.with_file_name("app.rava")
        };
        fs::write(target, "changed after analysis").unwrap();
        let error = package.write_lock(&lock).unwrap_err();
        assert_eq!(
            error.code,
            if standard {
                "E_STANDARD_LIBRARY"
            } else {
                "E_LOCK_CONFLICT"
            }
        );
        assert_eq!(fs::read(lock_path).unwrap(), original);
        assert!(fs::read_dir(path.parent().unwrap()).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".rava.lock.pending-")
        }));
    }
}

#[test]
fn project_only_lock_retains_its_envelope_and_rejects_historical_interface_hashes() {
    let f = Fixture::new();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/packages/markup");
    for name in ["rava.toml", "app.rava", "cards.rava"] {
        fs::copy(fixture.join(name), f.0.join(name)).unwrap();
    }
    let package = Package::load_with_context(
        &f.0.join("rava.toml"),
        &StandardContext::from_root("unused"),
    )
    .unwrap();
    let program = package.compile(None).unwrap();
    let lock = package.lock_data(&program).unwrap();
    let mut historical_cards = package.interfaces(&program).unwrap()
        [&rava_source::identity::ModuleIdentity::Project {
            domain: "Cards".into(),
        }]
        .clone();
    // Retain the pre-concept interface record as historical qualification evidence.
    historical_cards["version"] = json!(1);
    historical_cards.as_object_mut().unwrap().remove("concepts");
    assert_eq!(
        historical_cards["declarations"]["type:Cards.CardProperties"]["fields"][0]["type"],
        json!({"name":"String"})
    );
    // Reproduce the old example's hash by undoing only 6117f95's primitive
    // representation change in the public declaration and reachable layout.
    historical_cards["declarations"]["type:Cards.CardProperties"]["fields"][0]["type"] =
        json!("String");
    historical_cards["reachable_layouts"]["Cards.CardProperties"]["fields"][0]["type"] =
        json!("String");
    assert_eq!(
        rava_compiler::package::hash(historical_cards.to_string().as_bytes()),
        "9cd8fa0e969d2cc05803474e1234149d3f68ba1d24a3076b38a2c34eaa0adef0"
    );
    // Baseline: reviewed pre-E01 569e930. The hash above is the Cards interface
    // the example lock recorded before 6117f95, which retained primitive name
    // spans as Named types: its String interface value changed from "String" to
    // {"name":"String"} before E01. The inline record binds this regression to
    // that reviewed baseline, and the checked-in example lock must match it.
    let expected = r#"{
  "adapters": null,
  "compiler_profile": "M06-04-tasks",
  "graph_hash": "98fa6ee652cfb99f0bf3b2e834c6b9cc85d585581a4aaad7613201438e84ad7c",
  "language": "0.1",
  "lock_version": 1,
  "manifest_hash": "210cba9fa284ce2881de9eff65a7f7948510f30ce6cdca018531a360d489ae4d",
  "modules": {
    "App": {
      "dependency_hash": "2694cbeb53966951a4e5fe4ec8fc0dc09191a8235028b027c66952f36f9effa6",
      "imports": {
        "Cards": "Cards"
      },
      "interface_hash": "a03a8ba1385112efcfec499a47eecb85087fc6cacf64fd6ffdb82e8ccf762902",
      "path": "app.rava",
      "source_hash": "b30b9c5bb6be07d2f5f44c5eea9e26189c8543729e5160f4e29a5e2a3bffee65"
    },
    "Cards": {
      "dependency_hash": "1bc7f42ca4a065b61c0a3c327b62a12497996b1656d03fc97f5da3c6f4aae427",
      "imports": {},
      "interface_hash": "1c76981b65bf560ee5eb9ceec036712b8803a8e615f63ab2629f87d1c00bc1f7",
      "path": "cards.rava",
      "source_hash": "0be6adb7af45dda91df620ee4fbdbb093b5a68f20556374f026aa7c59de7829e"
    }
  },
  "profiles": {
    "entities": "web_atoms-0.2.6",
    "html": "rava-safe-0.1-m06-02",
    "json": "rfc8259-rava-exact-1",
    "jsx": "rava-safe-0.1-m06-02",
    "markdown": "commonmark-0.31.2-safe",
    "markdown_parser": "pulldown-cmark-0.13.4",
    "markdown_serializer": "pulldown-cmark-to-cmark-22.0.0",
    "time_data": "jiff-tzdb-0.1.8/2026c",
    "unicode": "16.0.0",
    "url": "url-2.5.8"
  }
}
"#;
    let historical: serde_json::Value = serde_json::from_str(expected).unwrap();
    assert_eq!(lock["lock_version"], historical["lock_version"]);
    assert_eq!(lock["compiler_profile"], historical["compiler_profile"]);
    // The example's manifest has since moved to the current language, so its hash differs too.
    assert_ne!(lock["manifest_hash"], historical["manifest_hash"]);
    assert_eq!(lock["profiles"]["concepts"], "rava.concepts/1");
    assert_ne!(lock["graph_hash"], historical["graph_hash"]);
    fs::write(f.0.join("rava.lock"), expected).unwrap();
    assert_eq!(
        package.check_lock(&lock, false).unwrap_err().code,
        "E_LOCK_STALE"
    );
    assert_eq!(fs::read_to_string(f.0.join("rava.lock")).unwrap(), expected);
}

#[cfg(unix)]
#[test]
fn installed_aliases_are_inspected_as_verified_sources_and_refuse_project_mapping() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let context = f.bundle("library");
    let installed = context.selected_root().unwrap().join("Rava/String.rava");
    let alias = f.0.join("alias.rava");
    symlink(&installed, &alias).unwrap();
    let hardlink = f.0.join("hardlink.rava");
    fs::hard_link(&installed, &hardlink).unwrap();
    for path in [&alias, &hardlink, &installed] {
        let verified = context.source_for_path(path).unwrap().unwrap();
        assert_eq!(
            Path::new(verified.name()),
            fs::canonicalize(&installed).unwrap()
        );
    }
    let path = f.package(
        &[("Rava.String", "string.rava", "domain Rava.String\n")],
        "",
    );
    let mapped = path.with_file_name("string.rava");
    fs::remove_file(&mapped).unwrap();
    fs::hard_link(&installed, &mapped).unwrap();
    assert_eq!(
        Package::load_with_context(&path, &context)
            .unwrap_err()
            .diagnostics[0]
            .code,
        "E_MODULE_PATH"
    );
    let overlay = source(
        &mapped,
        "domain Rava.String\npublic def invented() ret Nat =\n  return 0\n",
    );
    assert_eq!(
        Package::load_with_overlays_and_context(
            &path,
            &BTreeMap::from([(fs::canonicalize(&mapped).unwrap(), overlay)]),
            &context
        )
        .unwrap_err()
        .diagnostics[0]
            .code,
        "E_MODULE_PATH"
    );
    fs::remove_file(&mapped).unwrap();
    fs::copy(&installed, &mapped).unwrap();
    let copy = Package::load_with_context(&path, &context).unwrap();
    assert!(
        copy.modules[&rava_source::identity::ModuleIdentity::Project {
            domain: "Rava.String".into()
        }]
            .is_project()
    );
    assert!(
        copy.compile(None).is_err(),
        "copied wrappers must not acquire private intrinsic authority"
    );
}

#[cfg(unix)]
#[test]
fn loader_refuses_catalog_and_source_symlinks_below_the_selected_root() {
    use std::os::unix::fs::symlink;
    for relative in ["catalog.json", "Rava/String.rava", "Rava"] {
        let f = Fixture::new();
        let context = f.bundle("library");
        let path = context.selected_root().unwrap().join(relative);
        let moved = f.0.join("moved");
        fs::rename(&path, &moved).unwrap();
        symlink(&moved, &path).unwrap();
        assert_eq!(
            context.load(&selected(), None).unwrap_err().code,
            "E_STANDARD_LIBRARY"
        );
    }
}

#[test]
fn imported_diagnostics_retain_the_imported_snapshot_and_original_bytes() {
    let f = Fixture::new();
    let context = f.bundle("library");
    let broken = "# café 🌱\r\ndomain Broken\r\npublic def value() ret Missing =\r\n  return 0\r\n";
    let path = f.package(
        &[("App", "app.rava", MAIN), ("Broken", "broken.rava", broken)],
        SELECTED,
    );
    let package = Package::load_with_context(&path, &context).unwrap();
    let errors = package.compile(None).unwrap_err();
    let imported = &package.modules[&rava_source::identity::ModuleIdentity::Project {
        domain: "Broken".into(),
    }]
        .source;
    assert!(errors.iter().flat_map(|error| &error.labels).any(|label| {
        imported
            .slice(label.span)
            .is_ok_and(|text| text == "Missing")
    }));
    assert_eq!(imported.text(), broken);
}
