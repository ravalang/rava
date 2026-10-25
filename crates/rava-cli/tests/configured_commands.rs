#![cfg(unix)]

#[path = "../../rava-source/test_support/configuration.rs"]
mod configuration_fixture;

use rava_source::configuration::ObjectKind;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

const PROJECT: &str = "[project]\nname='configured-cli'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";

#[test]
fn compiled_bridge_profiles_survive_catalog_admission_and_selection() {
    use rava_source::configuration::{
        BuildProfile, ConfigurationSelection, MAX_CONFIGURATION_BYTES,
    };
    let catalog = configuration_fixture::catalog(rava_compiler::metadata::digest);
    let bytes = catalog
        .object_bytes(&catalog.record().private_bridge)
        .unwrap();
    assert_eq!(bytes, rava_stdlib::BRIDGE_BYTES);
    let bridge: Value = serde_json::from_slice(bytes).unwrap();
    let modules: Vec<_> = bridge["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|profile| profile["module"].as_str().unwrap())
        .collect();
    assert_eq!(modules, ["Rava.Pattern", "Rava.Url", "Rava.Console"]);
    catalog
        .select(
            ConfigurationSelection {
                root_configuration: None,
                root_features: &[],
                target: rava_stdlib::TARGET,
                profile: BuildProfile::Development,
            },
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap();
}

struct Fixture {
    root: PathBuf,
    selection: PathBuf,
    standard: PathBuf,
}
impl Fixture {
    fn new(local_dependency: bool, named: bool) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-configured-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let cache = root.join("cache");
        fs::create_dir(&cache).unwrap();
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o700)).unwrap();
        // Semantic identities use the exact compiled release bytes. Native
        // payloads remain fixtures; these checks run only selection/reference.
        let catalog = configuration_fixture::catalog(rava_compiler::metadata::digest);
        let catalog_file = root.join("catalog.json");
        fs::write(&catalog_file, catalog.canonical_bytes()).unwrap();
        let mut objects = Vec::new();
        let mut inventories = Vec::new();
        for object in &catalog.record().objects {
            let path = root.join(object.digest.as_str());
            fs::write(&path, catalog.object_bytes(&object.digest).unwrap()).unwrap();
            objects.push(json!({"digest":object.digest.as_str(),"file":path}));
            if matches!(
                object.kind,
                ObjectKind::Artifact | ObjectKind::NativeTool | ObjectKind::ToolData
            ) {
                inventories.push(json!({"inventory":object.digest.as_str(),"root":root.join(format!("native-{}",object.digest.as_str()))}));
            }
        }
        let bindings_file = root.join("bindings.json");
        write_json(
            &bindings_file,
            &json!({"schema":"rava.local-catalog-bindings","version":1,"catalog":catalog.digest().as_str(),"objects":objects,"inventories":inventories,"reports":[root.join("qualification.json")]}),
        );
        let row = catalog
            .record()
            .rows
            .iter()
            .find(|row| {
                row.target == rava_stdlib::TARGET
                    && row.profile == rava_source::configuration::BuildProfile::Development
            })
            .unwrap();
        let selection = root.join("selection.json");
        write_json(
            &selection,
            &json!({"schema":"rava.host-selection","version":1,"catalog":catalog.digest().as_str(),"catalog_file":catalog_file,"bindings_file":bindings_file,"input_store":cache,"target":row.target,"profile":"development","approved":[{"target":row.target,"profile":"development","qualification":row.qualification.as_str()}]}),
        );
        let standard = root.join("standard");
        rava_stdlib::write_payload(&standard).unwrap();
        let this = Self {
            root,
            selection,
            standard,
        };
        let dependency = if local_dependency {
            fs::create_dir(this.root.join("lib")).unwrap();
            this.put("lib/rava.toml", &format!("{PROJECT}[package]\nname='local-library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='library.rava'\n"));
            this.put(
                "lib/library.rava",
                "domain Library\r\npublic def answer() ret Int =\r\n  return 42\r\n",
            );
            "[dependencies.Lib]\npath='lib/rava.toml'\n"
        } else {
            ""
        };
        let rows = if named {
            format!(
                "[build]\nschema=1\nfeatures=['compact']\n[[build.configurations]]\nname='standard'\ntarget='{}'\nprofile='development'\nfeatures=[]\n[[build.configurations]]\nname='compact'\ntarget='{}'\nprofile='development'\nfeatures=['compact']\n[build.modules.App]\nalternatives=[{{configuration='standard',path='app.rava'}},{{configuration='compact',path='compact.rava'}}]\n",
                rava_stdlib::TARGET,
                rava_stdlib::TARGET
            )
        } else {
            String::new()
        };
        this.put(
            "rava.toml",
            &format!("{PROJECT}[modules]\nApp='app.rava'\n{dependency}{rows}"),
        );
        this.put("app.rava", &this.source(local_dependency, 0));
        if named {
            this.put("compact.rava", &this.source(local_dependency, 1));
        }
        this
    }
    fn source(&self, dependency: bool, bonus: usize) -> String {
        let import = if dependency {
            "import Lib.Library as L\n"
        } else {
            ""
        };
        let answer = if dependency { "call L.answer()" } else { "42" };
        format!("domain App\n{import}## @rava 1\n## café 🌱\n## @example documented-failure test\n## ```rava\n## domain Example\n## def main() ret Bool =\n##   return false\n## ```\npublic def answer() ret Int =\n  return {answer}\ndef main() ret Int =\n  return call answer() + {bonus}\n## @rava 1\n## @test\ndef succeeds() ret Bool =\n  return call answer() is 42\n## @rava 1\n## @test\ndef fails() ret Bool =\n  return false\n").replace('\n', "\r\n")
    }
    fn put(&self, relative: &str, text: &str) {
        fs::write(self.root.join(relative), text).unwrap();
    }
    fn command(&self, action: &str, configured: bool, row: Option<&str>) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") {
                command.env_remove(key);
            }
        }
        command
            .arg(action)
            .arg("--manifest")
            .arg(self.root.join("rava.toml"))
            .env("RAVA_STANDARD_LIBRARY", &self.standard);
        if configured {
            command.arg("--toolchain").arg(&self.selection);
        }
        if let Some(row) = row {
            command.arg("--configuration").arg(row);
        }
        command
    }
    fn output(&self, action: &str, row: Option<&str>, extra: &[&str]) -> Output {
        self.command(action, true, row)
            .args(extra)
            .output()
            .unwrap()
    }
    fn lock(&self) -> Vec<u8> {
        fs::read(self.root.join("rava.lock")).unwrap()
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
fn success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}
fn value(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{error}: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn configured_lock_migration_preserves_legacy_pins_and_exact_configuration() {
    let f = Fixture::new(false, false);
    success(f.command("lock", false, None).output().unwrap());
    let legacy = f.lock();
    assert_eq!(
        serde_json::from_slice::<Value>(&legacy).unwrap()["lock_version"],
        1
    );
    assert!(!f.output("lock", None, &[]).status.success());
    assert_eq!(f.lock(), legacy);
    let locked = value(&success(f.output("lock", None, &["--migrate", "--json"])));
    assert_eq!(locked["version"], 3);
    let oracle = configuration_fixture::configuration(rava_compiler::metadata::digest);
    assert_eq!(locked["configuration_digest"], oracle.digest().as_str());
    let migrated = f.lock();
    let checked = value(&success(f.output("check", None, &["--json"])));
    assert_eq!(
        checked["configuration_digest"],
        locked["configuration_digest"]
    );
    assert_eq!(f.lock(), migrated);
    assert_eq!(success(f.output("reference", None, &[])).stdout, b"42\n");
    assert!(!f.output("lock", None, &["--migrate"]).status.success());
    assert_eq!(f.lock(), migrated);
}

#[test]
fn configured_local_dependency_requires_exact_row_and_checks_inactive_originals() {
    let f = Fixture::new(true, true);
    let absent = f.output("check", Some("standard"), &["--json"]);
    assert!(!absent.status.success());
    assert!(String::from_utf8_lossy(&absent.stderr).contains("E_LOCK_MISSING"));
    assert!(!f.output("lock", None, &[]).status.success());
    let selected = value(&success(f.output("lock", Some("standard"), &["--json"])));
    assert_eq!(selected["configuration"], "standard");
    let before = f.lock();
    assert_eq!(
        success(f.output("reference", Some("standard"), &[])).stdout,
        b"42\n"
    );
    let checked = value(&success(f.output("check", Some("standard"), &["--json"])));
    assert_eq!(
        checked["configuration_digest"],
        selected["configuration_digest"]
    );
    assert_eq!(checked["target"], rava_stdlib::TARGET);
    assert_eq!(f.lock(), before);
    assert!(!f.output("check", Some("Standard"), &[]).status.success());
    f.put(
        "compact.rava",
        "domain App\r\ndef main() ret Int =\r\n  return true\r\n",
    );
    let invalid = f.output("lock", Some("standard"), &["--json"]);
    assert!(!invalid.status.success());
    let diagnostics: Value = serde_json::from_slice(&invalid.stderr).unwrap();
    let original = diagnostics["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|diagnostic| diagnostic["code"] == "E_TYPE")
        .unwrap();
    assert!(original["labels"].as_array().unwrap().iter().any(|label| {
        label["source"]
            .as_str()
            .is_some_and(|source| source.ends_with("compact.rava"))
            && label["line"] == 3
    }));
    assert_eq!(f.lock(), before);
    f.put("compact.rava", &f.source(true, 1));
    let compact = value(&success(f.output("lock", Some("compact"), &["--json"])));
    assert_ne!(
        compact["configuration_digest"],
        selected["configuration_digest"]
    );
    assert_eq!(
        success(f.output("reference", Some("compact"), &[])).stdout,
        b"43\n"
    );
}

#[test]
fn configured_dependency_records_construct_through_their_import_alias() {
    let f = Fixture::new(true, false);
    f.put(
        "lib/library.rava",
        "domain Library\npublic type Box has\n  value of Int\npublic type Holder with any T has\n  item of T\npublic closed type Token has\n  code of Int\npublic type Envelope has\n  token of Token\n  and private stamp of Int\npublic def token(code of Int) ret Token =\n  return Token {code: code}\n",
    );
    f.put(
        "app.rava",
        "domain App\nimport Lib.Library as L\ndef main() ret Int =\n  let box be L.Box {value: 40}\n  let held be L.Holder {item: 2}\n  return box.value + held.item\n",
    );
    success(f.output("lock", None, &[]));
    assert_eq!(success(f.output("reference", None, &[])).stdout, b"42\n");
    let before = f.lock();
    for expression in [
        "L.Token {code: 42}",
        "L.Envelope {token: call L.token(code: 42), stamp: 7}",
    ] {
        f.put(
            "app.rava",
            &format!("domain App\nimport Lib.Library as L\ndef main() ret Bool =\n  let value be {expression}\n  return true\n"),
        );
        let refused = f.output("lock", None, &["--json"]);
        assert!(!refused.status.success(), "{expression}");
        let diagnostics: Value = serde_json::from_slice(&refused.stderr).unwrap();
        assert!(
            diagnostics["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|diagnostic| diagnostic["code"] == "E_PRIVATE"),
            "{expression}: {diagnostics}"
        );
        assert_eq!(f.lock(), before);
    }
}

#[test]
fn configured_reference_tests_and_documentation_keep_original_source_identity() {
    let f = Fixture::new(true, false);
    success(f.output("lock", None, &[]));
    let lock = f.lock();
    let listed = value(&success(f.output("test", None, &["--list", "--json"])));
    assert_eq!(listed["version"], 2);
    assert_eq!(listed["identity_profile"], "resolved-v2");
    assert_eq!(listed["discovered"].as_array().unwrap().len(), 2);
    let passed = value(&success(f.output(
        "test",
        None,
        &["--reference", "--entry", "App.succeeds", "--json"],
    )));
    assert_eq!(passed["status"], "passed");
    assert_eq!(
        passed["configuration_digest"],
        listed["configuration_digest"]
    );
    assert_eq!(passed["receipts"][0]["settlement"], "completed");
    assert_eq!(passed["receipts"][0]["status"], "passed");
    let failed_output = f.output(
        "test",
        None,
        &["--reference", "--entry", "App.fails", "--json"],
    );
    assert_eq!(failed_output.status.code(), Some(1));
    let failed = value(&failed_output);
    assert_eq!(failed["receipts"][0]["assertion"], "failed");
    assert!(
        failed["receipts"][0]["diagnostics"][0]["labels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|label| label["source"]
                .as_str()
                .is_some_and(|name| name.ends_with("app.rava"))
                && label["line"] == 21)
    );
    let documentation = value(&success(f.output("doc", None, &["--json"])));
    assert!(documentation["tests"].is_null());
    let examples_output = f.output("test", None, &["--reference", "--doc", "--json"]);
    assert_eq!(examples_output.status.code(), Some(1));
    let examples = value(&examples_output);
    assert_eq!(examples["receipts"][0]["status"], "failed");
    assert!(
        examples["receipts"][0]["diagnostics"][0]["labels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|label| label["source"]
                .as_str()
                .is_some_and(|name| name.ends_with("app.rava"))
                && (5..=10).contains(&label["line"].as_u64().unwrap_or(0)))
    );
    assert_eq!(f.lock(), lock);
}

#[test]
fn configured_formatter_publishes_only_application_owned_sources() {
    let f = Fixture::new(true, false);
    let source = f
        .source(true, 0)
        .replace("call answer() + 0", "call answer()+0");
    f.put("app.rava", &source);
    success(f.output("lock", None, &[]));
    let before = f.lock();
    let library = fs::read(f.root.join("lib/library.rava")).unwrap();
    let inspected = value(&f.output("format", None, &["--check", "--json"]));
    assert_eq!(inspected["changed"].as_array().unwrap().len(), 1);
    assert!(
        inspected["changed"][0]
            .as_str()
            .unwrap()
            .ends_with("app.rava")
    );
    assert_eq!(
        fs::read(f.root.join("app.rava")).unwrap(),
        source.as_bytes()
    );
    success(f.output("format", None, &["--json"]));
    assert_ne!(
        fs::read(f.root.join("app.rava")).unwrap(),
        source.as_bytes()
    );
    assert_eq!(fs::read(f.root.join("lib/library.rava")).unwrap(), library);
    assert_eq!(f.lock(), before);
    assert!(!f.output("check", None, &[]).status.success());
    success(f.output("lock", None, &[]));
    success(f.output("format", None, &["--check"]));
}
