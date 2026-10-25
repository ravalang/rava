use super::*;
use crate::package::{external::MAX_METADATA_BYTES, local::revalidate};
use rava_source::configuration::{ConfigurationSelection, MAX_CONFIGURATION_BYTES};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use crate::configuration_fixture;

const PROJECT: &str = "[project]\nname='Café 🌱'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-configured-capture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn put(&self, path: &str, bytes: impl AsRef<[u8]>) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    fn app(&self, extra: &str, source: &str) {
        self.put(
            "app/rava.toml",
            format!("{PROJECT}[modules]\nApp='main.rava'\n{extra}"),
        );
        self.put("app/main.rava", source);
    }
    fn context(&self) -> StandardContext {
        StandardContext::from_root(self.0.join("standard"))
    }
    fn load(&self, c: Arc<CheckedConfiguration>, retained: usize) -> Result<Package, PackageError> {
        Package::capture_configured(&self.0.join("app/rava.toml"), c, &self.context(), retained)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn configuration() -> Arc<CheckedConfiguration> {
    Arc::new(configuration_fixture::configuration(crate::package::hash))
}
fn run(p: &Package) -> String {
    rava_reference::execute(&p.compile(None).unwrap(), Default::default())
        .unwrap()
        .output
}

#[test]
fn live_capture_keeps_configuration_equal_copies_and_filesystem_observations() {
    let f = Fixture::new();
    let c = configuration();
    for directory in ["left", "right"] {
        f.put(&format!("{directory}/rava.toml"), format!("{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='main.rava'\n"));
        f.put(
            &format!("{directory}/main.rava"),
            "domain Library\n# café 🌱\npublic def answer() ret Int =\n  return 21\n",
        );
    }
    f.app("[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n", "domain App\nimport Left.Library as L\nimport Right.Library as R\ndef main() ret Int =\n  return call L.answer() plus call R.answer()\n");
    let p = f.load(c.clone(), 512).unwrap();
    assert!(Arc::ptr_eq(p.configuration().unwrap(), &c));
    assert_eq!(run(&p), "42\n");
    let graph = p.resolved_sources().unwrap();
    assert_eq!(graph.discovery().nodes().len(), 3);
    assert_eq!(graph.instances().instances().len(), 2);
    let left = graph.discovery().nodes()[1].files()[0].source();
    let right = graph.discovery().nodes()[2].files()[0].source();
    assert_eq!(left.text(), right.text());
    assert_ne!(left.file(), right.file());
    assert!(left.text().contains("café 🌱"));
    revalidate(graph.discovery()).unwrap();
    f.put(
        "right/main.rava",
        "domain Library\npublic def answer() ret Int =\n  return 22\n",
    );
    assert!(revalidate(graph.discovery()).is_err());
}

#[test]
fn configured_capture_uses_and_revalidates_selected_standard_bytes() {
    let f = Fixture::new();
    for file in rava_stdlib::PAYLOAD_FILES {
        f.put(&format!("standard/{}", file.path), file.bytes);
    }
    f.app("[standard]\nmodules=['Rava.String']\n", "domain App\nimport Rava.String as Strings\ndef main() ret Nat =\n  return call Strings.grapheme count(of: \"é🌱\")\n");
    let p = f.load(configuration(), 0).unwrap();
    assert_eq!(run(&p), "2\n");
    assert!(
        p.resolved_sources()
            .unwrap()
            .sources()
            .iter()
            .any(|s| matches!(
                s.module(),
                rava_source::identity::ModuleIdentity::Standard { .. }
            ))
    );
    // New capture reads the currently selected Standard originals.
    let selected = p
        .resolved_sources()
        .unwrap()
        .sources()
        .iter()
        .find(|s| {
            matches!(
                s.module(),
                rava_source::identity::ModuleIdentity::Standard { .. }
            )
        })
        .unwrap();
    fs::write(selected.snapshot().name(), "changed").unwrap();
    assert!(f.load(configuration(), 0).is_err());
}

#[test]
fn selected_root_row_must_be_declared_in_the_original_manifest() {
    let f = Fixture::new();
    f.app("", "domain App\ndef main() ret Int =\n  return 42\n");
    let c = configuration();
    let selected = Arc::new(
        c.catalog()
            .select(
                ConfigurationSelection {
                    root_configuration: Some("conditional"),
                    root_features: &[],
                    target: &c.record().target,
                    profile: c.record().profile,
                },
                MAX_CONFIGURATION_BYTES,
            )
            .unwrap(),
    );
    let error = f.load(selected, 0).err().unwrap();
    assert!(
        error.diagnostics[0]
            .message
            .to_ascii_lowercase()
            .contains("manifest")
    );
    assert!(
        error.diagnostics[0]
            .labels
            .iter()
            .any(|label| error.sources.iter().any(|source| {
                source.name().ends_with("rava.toml") && source.slice(label.span).is_ok()
            }))
    );
}

#[test]
fn captured_build_rows_keep_the_original_manifest_anchor() {
    let f = Fixture::new();
    f.app(
        "[build]\n",
        "domain App\ndef main() ret Int =\n  return 42\n",
    );
    let error = f.load(configuration(), 0).err().unwrap();
    assert!(error.diagnostics.iter().any(|d| d.labels.iter().any(|l| {
        l.primary
            && error
                .sources
                .iter()
                .any(|s| s.name().ends_with("rava.toml") && s.slice(l.span).is_ok())
    })));
    assert!(
        error
            .diagnostics
            .iter()
            .any(|d| d.message.contains("build") || d.notes.iter().any(|n| n.contains("build")))
    );
}

#[test]
fn foreign_compiler_configuration_is_rejected_before_live_paths() {
    let f = Fixture::new();
    let mut compiler: serde_json::Value =
        serde_json::from_slice(rava_stdlib::COMPILER_IDENTITY_BYTES).unwrap();
    compiler["sources"][0]["sha256"] = serde_json::Value::String("0".repeat(64));
    let compiler = rava_source::canonical::encode(&compiler, 16 * 1024 * 1024).unwrap();
    let catalog = configuration_fixture::catalog_with_compiler(crate::package::hash, &compiler);
    let selected = Arc::new(
        catalog
            .select(
                ConfigurationSelection {
                    root_configuration: None,
                    root_features: &[],
                    target: rava_stdlib::TARGET,
                    profile: rava_source::configuration::BuildProfile::Development,
                },
                MAX_CONFIGURATION_BYTES,
            )
            .unwrap(),
    );
    assert_ne!(
        selected.catalog().record().compiler.as_str(),
        rava_stdlib::COMPILER_DIGEST
    );
    let error = f.load(selected, 0).err().unwrap();
    assert!(error.diagnostics[0].message.contains("different compiler"));
    assert!(error.sources.is_empty());
}

#[test]
fn live_capture_carries_the_entire_external_metadata_baseline() {
    let f = Fixture::new();
    f.app("", "domain App\ndef main() ret Int =\n  return 42\n");
    let c = configuration();
    let base = f
        .load(c.clone(), 0)
        .unwrap()
        .resolved_sources()
        .unwrap()
        .metadata_bytes();
    let with = f.load(c.clone(), 4096).unwrap();
    assert_eq!(
        with.resolved_sources().unwrap().metadata_bytes(),
        base + 4096
    );
    let mut low = 0;
    let mut high = MAX_METADATA_BYTES;
    while low < high {
        let mid = low + (high - low) / 2;
        if f.load(c.clone(), MAX_METADATA_BYTES - mid).is_ok() {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    assert!(f.load(c.clone(), MAX_METADATA_BYTES - low).is_ok());
    let short = f
        .load(c.clone(), MAX_METADATA_BYTES - low + 1)
        .err()
        .unwrap();
    assert!(short.diagnostics.iter().any(|d| d.code == "E_LIMIT"));
    let absent = Package::capture_configured(
        &f.0.join("absent/rava.toml"),
        c,
        &f.context(),
        MAX_METADATA_BYTES,
    )
    .err()
    .unwrap();
    assert_eq!(absent.diagnostics[0].code, "E_LIMIT");
    assert!(absent.sources.is_empty());
}

#[test]
fn configured_packages_admit_every_bundled_module_of_their_language() {
    // Design 116: preparing the whole bundled library fits the work cursor,
    // so a configured package may admit every module its language offers,
    // checked under the language its manifest selects.
    let catalog: serde_json::Value = serde_json::from_slice(rava_stdlib::CATALOG_BYTES).unwrap();
    let domains = catalog["modules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["domain"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    for profile in [
        rava_core::LanguageProfile::V0_1,
        rava_core::LanguageProfile::V0_2,
        rava_core::LanguageProfile::V0_3,
    ] {
        let modules = domains
            .iter()
            .filter(|domain| rava_core::standard::module_profile(domain) <= profile)
            .collect::<Vec<_>>();
        let f = Fixture::new();
        for file in rava_stdlib::PAYLOAD_FILES {
            f.put(&format!("standard/{}", file.path), file.bytes);
        }
        let admitted = modules
            .iter()
            .map(|domain| format!("'{domain}'"))
            .collect::<Vec<_>>()
            .join(",");
        let imports = modules
            .iter()
            .enumerate()
            .map(|(position, domain)| format!("import {domain} as M{position}\n"))
            .collect::<String>();
        f.put(
            "app/rava.toml",
            format!(
                "{}[modules]\nApp='main.rava'\n[standard]\nmodules=[{admitted}]\n",
                PROJECT.replace(
                    "language='0.0.1'",
                    &format!("language='{}'", profile.language())
                )
            ),
        );
        f.put(
            "app/main.rava",
            format!("domain App\n{imports}def main() ret Int =\n  return 1\n"),
        );
        let p = f
            .load(configuration(), 0)
            .unwrap_or_else(|error| panic!("{profile:?}: {:?}", error.diagnostics));
        assert_eq!(run(&p), "1\n", "{profile:?}");
    }
}
