use super::*;
use crate::configuration_fixture as fixture_catalog;
use rava_source::configuration::ObjectKind;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture {
    root: PathBuf,
    selection: PathBuf,
    standard: StandardContext,
}
impl Fixture {
    fn new(standard: bool) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-host-session-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let cache = root.join("cache");
        fs::create_dir(&cache).unwrap();
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o700)).unwrap();
        let catalog = fixture_catalog::catalog(super::super::hash);
        let catalog_file = root.join("catalog.json");
        fs::write(&catalog_file, catalog.canonical_bytes()).unwrap();
        let mut objects = Vec::new();
        let mut inventories = Vec::new();
        for object in &catalog.record().objects {
            let file = root.join(object.digest.as_str());
            fs::write(&file, catalog.object_bytes(&object.digest).unwrap()).unwrap();
            objects.push(json!({"digest":object.digest.as_str(),"file":file}));
            if matches!(
                object.kind,
                ObjectKind::Artifact | ObjectKind::NativeTool | ObjectKind::ToolData
            ) {
                inventories.push(json!({"inventory":object.digest.as_str(),"root":root.join(format!("native-{}",object.digest.as_str()))}));
            }
        }
        let bindings = root.join("bindings.json");
        write_json(
            &bindings,
            &json!({"schema":"rava.local-catalog-bindings","version":1,"catalog":catalog.digest().as_str(),"objects":objects,"inventories":inventories,"reports":[root.join("qualification.json")]}),
        );
        let selected = catalog
            .record()
            .rows
            .iter()
            .find(|r| {
                r.target == rava_stdlib::TARGET
                    && r.profile == rava_source::configuration::BuildProfile::Development
            })
            .unwrap();
        let selection = root.join("selection.json");
        write_json(
            &selection,
            &json!({"schema":"rava.host-selection","version":1,"catalog":catalog.digest().as_str(),"catalog_file":catalog_file,"bindings_file":bindings,"input_store":cache,"target":selected.target,"profile":"development","approved":[{"target":selected.target,"profile":"development","qualification":selected.qualification.as_str()}]}),
        );
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        let this = Self {
            root,
            selection,
            standard: StandardContext::from_root(bundle),
        };
        this.put("rava.toml", &format!("[project]\nname='configured'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[modules]\nApp='app.rava'\n[grants]\n{}", if standard { "[standard]\nmodules=['Rava.String']\n" } else { "" }));
        this.put(
            "app.rava",
            "domain App\ndef main() ret Int =\n  return 42\n",
        );
        this
    }
    fn put(&self, name: &str, text: &str) {
        fs::write(self.root.join(name), text).unwrap();
    }
    fn manifest(&self) -> PathBuf {
        self.root.join("rava.toml")
    }
    fn session(&self) -> HostSession {
        HostSession::open(&self.selection, 2048).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn write_json(path: &Path, value: &Value) {
    fs::write(
        path,
        rava_source::canonical::encode(value, 16 * 1024 * 1024).unwrap(),
    )
    .unwrap();
}

pub(super) fn with_session(inspect: impl FnOnce(&HostSession)) {
    let f = Fixture::new(false);
    let session = f.session();
    inspect(&session);
}

pub(crate) fn with_locked_session(
    standard: bool,
    prepare: impl FnOnce(&Path),
    inspect: impl FnOnce(&HostSession, &Path, &StandardContext),
) {
    let f = Fixture::new(standard);
    prepare(&f.root);
    let session = f.session();
    session
        .update_lock(&f.manifest(), None, &f.standard, false, 0)
        .unwrap();
    inspect(&session, &f.manifest(), &f.standard);
}

#[test]
fn public_selected_session_requires_lock_and_reuses_exact_stored_configuration() {
    let f = Fixture::new(false);
    let session = f.session();
    let absent = session
        .load_package(&f.manifest(), None, &f.standard, 4096)
        .unwrap_err();
    assert_eq!(absent.diagnostics[0].code, "E_LOCK_MISSING");
    let locked = session
        .update_lock(&f.manifest(), None, &f.standard, false, 4096)
        .unwrap();
    let configuration = locked.configuration().unwrap();
    let oracle = fixture_catalog::configuration(super::super::hash);
    assert_eq!(configuration.canonical_bytes(), oracle.canonical_bytes());
    let restored = session
        .restore_configuration(configuration.digest().as_str(), MAX_CONFIGURATION_BYTES)
        .unwrap();
    assert_eq!(configuration.canonical_bytes(), restored.canonical_bytes());
    let loaded = session
        .load_package(&f.manifest(), None, &f.standard, 4096)
        .unwrap();
    let program = loaded.compile_configured_with_retained(None, 0).unwrap();
    assert!(program.program().entry().is_some());
    f.put(
        "app.rava",
        "domain App\ndef main() ret Int =\n  return 43\n",
    );
    assert!(
        session
            .load_package(&f.manifest(), None, &f.standard, 4096)
            .is_err()
    );
    session
        .update_lock(&f.manifest(), None, &f.standard, false, 4096)
        .unwrap();
    session
        .load_package(&f.manifest(), None, &f.standard, 4096)
        .unwrap();
}

#[test]
fn named_manifest_rows_require_exact_explicit_host_target_and_profile() {
    let f = Fixture::new(false);
    let session = f.session();
    let manifest = fs::read_to_string(f.manifest()).unwrap();
    f.put("rava.toml", &format!("{manifest}[build]\nschema=1\nfeatures=['compact']\n[[build.configurations]]\nname='compact'\ntarget='{}'\nprofile='development'\nfeatures=['compact']\n", rava_stdlib::TARGET));
    assert!(
        session
            .select_manifest(&f.manifest(), None, 0, None)
            .is_err()
    );
    assert!(
        session
            .select_manifest(&f.manifest(), Some("missing"), 0, None)
            .is_err()
    );
    let selected = session
        .select_manifest(&f.manifest(), Some("compact"), 0, None)
        .unwrap();
    assert_eq!(selected.configuration.record().root_features, ["compact"]);
    assert_eq!(
        selected
            .configuration
            .record()
            .root_configuration
            .as_deref(),
        Some("compact")
    );
    let changed = fs::read_to_string(f.manifest())
        .unwrap()
        .replace("profile='development'", "profile='release'");
    f.put("rava.toml", &changed);
    let error = session
        .select_manifest(&f.manifest(), Some("compact"), 0, None)
        .err()
        .unwrap();
    assert!(!error.sources.is_empty());
    assert_eq!(error.diagnostics[0].code, "E_TOOLCHAIN");
}

#[test]
fn migration_preserves_complete_legacy_pins_and_rejects_changed_source() {
    for standard in [false, true] {
        let f = Fixture::new(standard);
        let legacy = Package::load_with_context(&f.manifest(), &f.standard).unwrap();
        let program = legacy.compile(None).unwrap();
        let data = legacy.lock_data(&program).unwrap();
        legacy.write_lock(&data).unwrap();
        let prior = fs::read(f.root.join("rava.lock")).unwrap();
        let session = f.session();
        assert!(
            session
                .update_lock(&f.manifest(), None, &f.standard, false, 0)
                .is_err()
        );
        f.put(
            "app.rava",
            "domain App\ndef main() ret Int =\n  return 43\n",
        );
        assert!(
            session
                .update_lock(&f.manifest(), None, &f.standard, true, 0)
                .is_err()
        );
        assert_eq!(fs::read(f.root.join("rava.lock")).unwrap(), prior);
        f.put(
            "app.rava",
            "domain App\ndef main() ret Int =\n  return 42\n",
        );
        session
            .update_lock(&f.manifest(), None, &f.standard, true, 0)
            .unwrap();
        session
            .load_package(&f.manifest(), None, &f.standard, 0)
            .unwrap();
        assert!(
            session
                .update_lock(&f.manifest(), None, &f.standard, true, 0)
                .is_err()
        );
    }
}

#[test]
fn selected_manifest_change_refuses_before_publication_and_exhaustion_preserves_inputs() {
    let f = Fixture::new(false);
    let session = f.session();
    let selected = session
        .select_manifest(&f.manifest(), None, 0, None)
        .unwrap();
    let changed = format!("{}\n# changed\n", selected.source.text());
    f.put("rava.toml", &changed);
    assert!(
        Package::update_selected_configured_lock(
            &f.manifest(),
            selected.configuration,
            &f.standard,
            session.input_store(),
            selected.retained,
            |key, remaining| session.restore_configuration(key, remaining),
            &selected.source,
            false,
            &mut |_| Ok(rava_source::native::LockedNative::default()),
        )
        .is_err()
    );
    assert!(!f.root.join("rava.lock").exists());
    assert!(HostSession::open(&f.selection, super::super::external::MAX_METADATA_BYTES).is_err());
    assert_eq!(fs::read_to_string(f.manifest()).unwrap(), changed);
}

fn dependency_package_for_legacy_lock(standard: bool) -> (Fixture, Value, Package) {
    let f = Fixture::new(standard);
    let legacy = Package::load_with_context(&f.manifest(), &f.standard).unwrap();
    let data = legacy.lock_data(&legacy.compile(None).unwrap()).unwrap();
    assert_eq!(data["lock_version"], if standard { 2 } else { 1 });
    let manifest = fs::read_to_string(f.manifest()).unwrap();
    fs::create_dir(f.root.join("lib")).unwrap();
    f.put(
        "lib/rava.toml",
        "[project]\nname='library'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[package]\nname='local-library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='library.rava'\n[grants]\n",
    );
    f.put(
        "lib/library.rava",
        "domain Library\npublic def answer() ret Int =\n  return 42\n",
    );
    f.put(
        "rava.toml",
        &format!("{manifest}# Café 🌱\r\n[dependencies.Lib]\r\npath='lib/rava.toml'\r\n"),
    );
    let session = f.session();
    session
        .update_lock(&f.manifest(), None, &f.standard, false, 0)
        .unwrap();
    let package = session
        .load_package(&f.manifest(), None, &f.standard, 0)
        .unwrap();
    assert!(package.resolved_sources().is_some());
    assert!(
        package
            .modules
            .values()
            .any(|unit| unit.role() == local::SourceRole::LocalDependency)
    );
    (f, data, package)
}

fn legacy_dependency_error(package: &Package) -> Diagnostic {
    let error = package
        .manifest
        .require_project_graph(&package.manifest_source)
        .unwrap_err();
    assert_eq!(error.code, "E_MANIFEST");
    assert_eq!(error.rule, Some("R065"));
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(error.labels.iter().any(|label| {
        package
            .manifest_source
            .slice(label.span)
            .is_ok_and(|text| text.contains("path='lib/rava.toml'"))
    }));
    error
}

#[test]
fn legacy_lock_read_and_publication_refuse_dependencies_before_io() {
    for standard in [false, true] {
        let (f, data, package) = dependency_package_for_legacy_lock(standard);
        let expected = legacy_dependency_error(&package);
        let lock = f.root.join("rava.lock");
        let v3 = fs::read(&lock).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&v3).unwrap()["version"], 3);
        let inputs = ["rava.toml", "app.rava", "lib/rava.toml", "lib/library.rava"]
            .map(|name| (name, fs::read(f.root.join(name)).unwrap()));

        // A public HostSession Package must keep its complete v3 baseline.
        assert_eq!(package.write_lock(&data).unwrap_err(), expected);
        assert_eq!(fs::read(&lock).unwrap(), v3);
        for required in [false, true] {
            assert_eq!(package.check_lock(&data, required).unwrap_err(), expected);
        }

        // Matching genuine v1/v2 bytes cannot admit the dependency package.
        let legacy_bytes = format!("{}\n", serde_json::to_string_pretty(&data).unwrap());
        fs::write(&lock, legacy_bytes.as_bytes()).unwrap();
        for required in [false, true] {
            assert_eq!(package.check_lock(&data, required).unwrap_err(), expected);
        }
        assert_eq!(package.write_lock(&data).unwrap_err(), expected);
        assert_eq!(fs::read(&lock).unwrap(), legacy_bytes.as_bytes());

        // The guard also precedes an absent lock and any publication artifacts.
        fs::remove_file(&lock).unwrap();
        let names = || {
            let mut entries: Vec<_> = fs::read_dir(&f.root)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            entries.sort();
            entries
        };
        let prior_names = names();
        for required in [false, true] {
            assert_eq!(package.check_lock(&data, required).unwrap_err(), expected);
        }
        assert_eq!(package.write_lock(&data).unwrap_err(), expected);
        assert!(!lock.exists());
        assert_eq!(names(), prior_names);
        for (name, bytes) in inputs {
            assert_eq!(fs::read(f.root.join(name)).unwrap(), bytes);
        }
    }
}

#[test]
fn legacy_capture_restore_refuses_dependency_origins() {
    let (f, _, package) = dependency_package_for_legacy_lock(false);
    let expected = legacy_dependency_error(&package);
    let prior_lock = fs::read(f.root.join("rava.lock")).unwrap();
    let capture = package.capture();
    assert_eq!(capture.version, 1);
    assert_eq!(capture.manifest.text, package.manifest_source.text());
    let errors = capture.restore().unwrap_err();
    assert_eq!(errors.len(), 1);
    let error = errors.into_iter().next().unwrap();
    assert_eq!(error.code, expected.code);
    assert_eq!(error.rule, expected.rule);
    assert_eq!(error.message, expected.message);
    assert_eq!(error.notes, expected.notes);
    error.explanation.as_ref().unwrap().validate().unwrap();
    // Restoring allocates a new snapshot, while retaining original byte ranges.
    let labels = |error: &Diagnostic| {
        error
            .labels
            .iter()
            .map(|label| (label.span.range(), label.message.clone(), label.primary))
            .collect::<Vec<_>>()
    };
    assert_eq!(labels(&error), labels(&expected));
    assert!(error.labels.iter().any(|label| capture.manifest.text
        [label.span.range()]
        .contains("path='lib/rava.toml'")));
    assert_eq!(fs::read(f.root.join("rava.lock")).unwrap(), prior_lock);
}

#[test]
fn legacy_lock_and_capture_controls_keep_v1_v2_scope() {
    for standard in [false, true] {
        let f = Fixture::new(standard);
        let package = Package::load_with_context(&f.manifest(), &f.standard).unwrap();
        let data = package.lock_data(&package.compile(None).unwrap()).unwrap();
        assert_eq!(data["lock_version"], if standard { 2 } else { 1 });
        package.check_lock(&data, false).unwrap();
        assert_eq!(
            package.check_lock(&data, true).unwrap_err().code,
            "E_LOCK_MISSING"
        );
        package.write_lock(&data).unwrap();
        package.check_lock(&data, true).unwrap();
        let prior_lock = fs::read(f.root.join("rava.lock")).unwrap();
        let capture = package.capture();
        let wire = serde_json::to_vec(&capture).unwrap();
        let restored = capture.restore().unwrap();
        assert!(restored.resolved_sources().is_none());
        assert_eq!(serde_json::to_vec(&restored.capture()).unwrap(), wire);
        assert_eq!(
            restored
                .lock_data(&restored.compile(None).unwrap())
                .unwrap(),
            data
        );
        assert_eq!(fs::read(f.root.join("rava.lock")).unwrap(), prior_lock);
    }
}

/// A pure-Rust adapter package (Design 111): one bridge in App, its crate and
/// its declaration.
fn native_package(f: &Fixture) {
    f.put(
        "app.rava",
        "domain App\ndef add one(to value of Int) ret Int =\n  return call _rava_adapter_add_one(value: value)\ndef main() ret Int =\n  return call add one(to: 41)\n",
    );
    fs::create_dir_all(f.root.join("native/src")).unwrap();
    f.put(
        "native/Cargo.toml",
        "[package]\nname = \"adder-adapter\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    f.put("native/Cargo.lock", "version = 4\n");
    f.put("native/notices.json", "{}\n");
    f.put("native/src/lib.rs", "// The adder adapter.\n");
    let input = |key: &str, path: &str| {
        json!({"key": key, "kind": "rust-source", "location": {"kind": "own", "path": path},
               "dependency_keys": [], "target": null, "license_record": "adder"})
    };
    write_json(
        &f.root.join("native/adapter.json"),
        &json!({"schema": "rava.native.declaration", "version": 1, "adapter_key": "adder",
            "profile": "value-v1", "sdk_contract": 1, "owner_module": "App",
            "operations": [{"key": "add-one", "bridge_binding": "_rava_adapter_add_one",
                "signature": {"parameters": [{"label": "value", "type": "Int"}], "result": "Int"},
                "effects": [], "grants": [], "resource_uses": [], "callback_policy": "none",
                "limits": {"input_bytes": 1024, "output_bytes": 1024, "scratch_bytes": 0,
                    "foreign_bytes": 0, "value_nodes": 8, "value_depth": 2, "work_units": 0,
                    "callback_calls": 0, "callback_depth": 0, "checkpoint_work_gap": 0},
                "contract_symbol": ["add one"]}],
            "native_inputs": [input("crate", "native/Cargo.toml"), input("lock", "native/Cargo.lock"),
                              input("source", "native/src/lib.rs")],
            "prerequisites": [], "recipe_paths": [], "license_inventory_path": "native/notices.json"}),
    );
    f.put(
        "rava.toml",
        "[project]\nname='configured'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[modules]\nApp='app.rava'\n[grants]\n[native]\ndeclarations=['native/adapter.json']\ninputs=['native/Cargo.lock','native/Cargo.toml','native/adapter.json','native/notices.json','native/src/lib.rs']\n",
    );
}

/// The selection row's own cc, as a host trust root would supply it.
fn native_composition() -> rava_source::configuration::NativeComposition {
    let catalog = fixture_catalog::catalog(super::super::hash);
    let row = catalog
        .record()
        .rows
        .iter()
        .find(|r| {
            r.target == rava_stdlib::TARGET
                && r.profile == rava_source::configuration::BuildProfile::Development
        })
        .unwrap();
    let cc = row
        .toolchain
        .native_tools
        .iter()
        .find(|tool| tool.key == "cc")
        .unwrap()
        .digest
        .clone();
    let other = rava_source::native::digest_bytes(b"tool");
    rava_source::configuration::NativeComposition::new(
        [
            ("ar".into(), other.clone()),
            ("cc".into(), cc),
            ("cxx".into(), other.clone()),
            ("ranlib".into(), other.clone()),
        ],
        other.clone(),
        other,
    )
    .unwrap()
}

/// Lock rows that agree with everything the compiler derives; the host's
/// part (admission, plan) is fixed.
fn native_rows(package: &Package) -> Result<rava_source::native::LockedNative, Diagnostic> {
    use rava_source::native::{LockedNative, NativeObservation, NativeSelection, Timestamp};
    let admission = rava_source::native::digest_bytes(b"admission");
    let derivations = package
        .adapter_derivations()
        .map_err(|mut diagnostics| diagnostics.remove(0))?;
    let mut locked = LockedNative::default();
    for declaration in crate::package::native::declarations(package)? {
        let derived = derivations
            .iter()
            .find(|derived| derived.path == declaration.path)
            .unwrap();
        locked.selections.push(NativeSelection {
            owner: declaration.owner.clone(),
            descriptor: derived.digest.clone(),
            recipe: crate::package::native::build_plan_digest(&declaration)?,
            executable_plan: rava_source::native::digest_bytes(b"plan"),
            admission: admission.clone(),
            closure: declaration.closure.clone(),
            prerequisites: declaration.prerequisites.clone(),
        });
    }
    locked.observations.push(NativeObservation {
        authority: "ravalang".into(),
        record_digest: admission,
        observed_at: Timestamp::from_seconds(1),
        next_review: Timestamp::from_seconds(2),
    });
    locked.sort();
    Ok(locked)
}

/// A lock refresh restores the previous request, native inputs included,
/// whether or not they changed since (Design 111).
#[test]
fn a_native_lock_refreshes_with_unchanged_and_changed_native_inputs() {
    let f = Fixture::new(false);
    native_package(&f);
    let composition = native_composition();
    let session = f.session();
    let lock = |session: &HostSession| {
        session.update_native_lock(
            &f.manifest(),
            None,
            &f.standard,
            false,
            0,
            &composition,
            &mut native_rows,
        )
    };
    let first = lock(&session).unwrap();
    let (_, recorded) = first.locked_native().unwrap();
    let closure = recorded.selections[0].closure.clone();
    drop(first);
    lock(&session).unwrap();
    session
        .load_native_package(&f.manifest(), None, &f.standard, 0, &composition)
        .unwrap();
    // Changed native bytes: the stale lock is refused, and the refresh
    // records the new closure.
    f.put("native/src/lib.rs", "// The adder adapter, revised.\n");
    assert!(
        session
            .load_native_package(&f.manifest(), None, &f.standard, 0, &composition)
            .is_err()
    );
    let refreshed = lock(&session).unwrap();
    let (_, recorded) = refreshed.locked_native().unwrap();
    assert_ne!(recorded.selections[0].closure, closure);
    drop(refreshed);
    // A new session restores the same request from the input store.
    let session = f.session();
    lock(&session).unwrap();
}
