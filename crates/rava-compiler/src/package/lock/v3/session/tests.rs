use super::*;
use crate::configuration_fixture;
use rava_source::configuration::{BuildProfile, ConfigurationSelection};
use std::{fs, path::PathBuf};
mod configured;

struct Fixture {
    root: PathBuf,
    configuration: Arc<CheckedConfiguration>,
}
impl Fixture {
    fn new(standard: bool) -> Self {
        use std::{
            os::unix::fs::DirBuilderExt,
            sync::atomic::{AtomicU64, Ordering},
        };
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "rava-lock-session-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        fs::create_dir(root.join("app")).unwrap();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(root.join("cache"))
            .unwrap();
        let f = Self {
            root,
            configuration: Arc::new(configuration_fixture::configuration(crate::package::hash)),
        };
        fs::write(f.manifest(), format!("[project]\nname='Café 🌱'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='main.rava'\n{}", if standard { "[standard]\nmodules=['Rava.String']\n" } else { "" })).unwrap();
        f.value(42);
        if standard {
            for file in rava_stdlib::PAYLOAD_FILES {
                let path = f.root.join("standard").join(file.path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, file.bytes).unwrap();
            }
        }
        f
    }
    fn manifest(&self) -> PathBuf {
        self.root.join("app/rava.toml")
    }
    fn lock(&self) -> PathBuf {
        self.root.join("app/rava.lock")
    }
    fn source(&self) -> PathBuf {
        self.root.join("app/main.rava")
    }
    fn value(&self, value: u32) {
        fs::write(
            self.source(),
            format!("domain App\n# café 🌱\ndef main() ret Int =\n  return {value}\n"),
        )
        .unwrap();
    }
    fn context(&self) -> StandardContext {
        StandardContext::from_root(self.root.join("standard"))
    }
    fn store(&self) -> InputStore {
        InputStore::open(&self.root.join("cache")).unwrap()
    }
    fn update(&self) -> Result<Package, PackageError> {
        Package::update_configured_lock(
            &self.manifest(),
            self.configuration.clone(),
            &self.context(),
            &self.store(),
            0,
            |_, _| panic!("same Configuration"),
        )
    }
    fn load(&self, retained: usize) -> Result<Package, PackageError> {
        Package::load_configured(
            &self.manifest(),
            self.configuration.clone(),
            &self.context(),
            &self.store(),
            retained,
            |_, _| panic!("same Configuration"),
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}
fn reject(result: Result<Package, PackageError>) -> PackageError {
    match result {
        Err(error) => error,
        Ok(_) => panic!("expected a rejected configured operation"),
    }
}
fn run(package: &Package) -> String {
    rava_reference::execute(&package.compile(None).unwrap(), Default::default())
        .unwrap()
        .output
}

#[test]
fn configured_loading_requires_a_complete_lock_and_retains_current_receipts() {
    let f = Fixture::new(false);
    let error = reject(f.load(0));
    assert_eq!(error.diagnostics[0].code, "E_LOCK_MISSING");
    assert_eq!(
        error.diagnostics[0].labels[0].span.file(),
        error.sources[0].file()
    );
    let before =
        Package::capture_configured(&f.manifest(), f.configuration.clone(), &f.context(), 0)
            .unwrap();
    let first = f.update().unwrap();
    assert_eq!(run(&first), "42\n");
    let raw = fs::read(f.lock()).unwrap();
    let locked = f.load(4096).unwrap();
    assert_eq!(run(&locked), "42\n");
    assert_eq!(fs::read(f.lock()).unwrap(), raw);
    let captured =
        Package::capture_configured(&f.manifest(), f.configuration.clone(), &f.context(), 0)
            .unwrap();
    // Publication changes the directory observation. Compare each returned
    // receipt with a direct capture of its own pre-publication revision.
    assert_eq!(first.metadata_bytes(), before.metadata_bytes());
    assert_eq!(locked.metadata_bytes(), captured.metadata_bytes() + 4096);
    let discovery_receipt =
        |p: &Package| p.resolved_sources().unwrap().discovery().metadata_bytes();
    assert_eq!(discovery_receipt(&first), discovery_receipt(&before));
    assert_eq!(
        discovery_receipt(&locked),
        discovery_receipt(&captured) + 4096
    );
    revalidate(&first, &f.context(), first.metadata_bytes()).unwrap();
    revalidate(&locked, &f.context(), locked.metadata_bytes()).unwrap();
    for value in [43, 44, 45] {
        f.value(value);
        reject(f.load(0));
        let before =
            Package::capture_configured(&f.manifest(), f.configuration.clone(), &f.context(), 0)
                .unwrap();
        let updated = f.update().unwrap();
        assert_eq!(run(&updated), format!("{value}\n"));
        assert_eq!(updated.metadata_bytes(), before.metadata_bytes());
        assert_eq!(discovery_receipt(&updated), discovery_receipt(&before));
        revalidate(&updated, &f.context(), updated.metadata_bytes()).unwrap();
        assert_eq!(run(&f.load(0).unwrap()), format!("{value}\n"));
    }
}

#[test]
fn explicit_configuration_change_rechecks_the_previous_lock_under_its_selection() {
    let f = Fixture::new(false);
    f.update().unwrap();
    let development = f.configuration.clone();
    let release = Arc::new(
        development
            .catalog()
            .select(
                ConfigurationSelection {
                    root_configuration: None,
                    root_features: &[],
                    target: &development.record().target,
                    profile: BuildProfile::Release,
                },
                METADATA,
            )
            .unwrap(),
    );
    let store = f.store();
    let context = f.context();
    let path = f.manifest();
    reject(Package::load_configured(
        &path,
        release.clone(),
        &context,
        &store,
        0,
        |_, _| panic!("current selection rejected before provider"),
    ));
    let mut calls = 0;
    let captured = Package::capture_configured(&path, release.clone(), &context, 0).unwrap();
    let updated = Package::update_configured_lock(
        &path,
        release.clone(),
        &context,
        &store,
        0,
        |key, remaining| {
            calls += 1;
            assert_eq!(key, development.digest().as_str());
            assert!(remaining < METADATA);
            Ok(development.clone())
        },
    )
    .unwrap();
    assert_eq!(calls, 1);
    assert!(Arc::ptr_eq(updated.configuration().unwrap(), &release));
    assert_eq!(captured.metadata_bytes(), updated.metadata_bytes());
    Package::load_configured(&path, release, &context, &store, 0, |key, _| {
        assert_eq!(key, development.digest().as_str());
        Ok(development.clone())
    })
    .unwrap();
}

#[test]
fn invalid_history_and_legacy_records_preserve_the_original_lock() {
    let f = Fixture::new(false);
    f.update().unwrap();
    let before = fs::read(f.lock()).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&before).unwrap();
    let request = value["graph"]["request_digest"].as_str().unwrap();
    fs::remove_file(f.root.join("cache/objects/sha256").join(request)).unwrap();
    f.value(43);
    let error = reject(f.update());
    assert_eq!(fs::read(f.lock()).unwrap(), before);
    assert!(
        error
            .diagnostics
            .iter()
            .flat_map(|e| &e.labels)
            .all(|l| error.sources.iter().any(|s| s.file() == l.span.file()))
    );
    for schema in [1, 2, 4] {
        let raw = format!("{{\"version\":{schema}}}\n");
        fs::write(f.lock(), &raw).unwrap();
        reject(f.update());
        assert_eq!(fs::read(f.lock()).unwrap(), raw.as_bytes());
    }
}

#[test]
fn settlement_rejects_concurrent_lock_source_and_standard_changes() {
    for kind in 0..3 {
        let f = Fixture::new(kind == 2);
        f.update().unwrap();
        let old = fs::read(f.lock()).unwrap();
        f.value(43);
        let mut expected = old.clone();
        let result = Package::update_configured_lock_with(
            &f.manifest(),
            f.configuration.clone(),
            &f.context(),
            &f.store(),
            0,
            |_, _| panic!("same Configuration"),
            |p| match kind {
                0 => {
                    expected = b"concurrent writer\n".to_vec();
                    fs::write(f.lock(), &expected).unwrap();
                }
                1 => f.value(44),
                _ => {
                    let unit = p
                        .modules
                        .values()
                        .find(|m| {
                            matches!(
                                m.owner(),
                                rava_source::identity::ModuleIdentity::Standard { .. }
                            )
                        })
                        .unwrap();
                    fs::write(f.root.join("standard").join(&unit.path), "changed Standard")
                        .unwrap();
                }
            },
        );
        let error = reject(result);
        assert_eq!(
            error.diagnostics[0].code, "E_LOCK_CONFLICT",
            "{:?}",
            error.diagnostics
        );
        assert_eq!(fs::read(f.lock()).unwrap(), expected);
    }
}

#[test]
fn settlement_rejects_replaced_application_directory() {
    let f = Fixture::new(false);
    f.update().unwrap();
    let before = fs::read(f.lock()).unwrap();
    f.value(43);
    let result = Package::update_configured_lock_with(
        &f.manifest(),
        f.configuration.clone(),
        &f.context(),
        &f.store(),
        0,
        |_, _| panic!("same Configuration"),
        |_| {
            fs::rename(f.root.join("app"), f.root.join("previous-app")).unwrap();
            fs::create_dir(f.root.join("app")).unwrap();
            fs::write(f.lock(), "new directory lock").unwrap();
        },
    );
    assert_eq!(reject(result).diagnostics[0].code, "E_LOCK_CONFLICT");
    assert_eq!(
        fs::read(f.root.join("previous-app/rava.lock")).unwrap(),
        before
    );
    assert_eq!(fs::read(f.lock()).unwrap(), b"new directory lock");
}

#[test]
fn ordinary_load_admits_its_complete_live_peak() {
    let f = Fixture::new(false);
    f.update().unwrap();
    f.value(43);
    f.update().unwrap();
    let (mut low, mut high) = (0, METADATA);
    while low < high {
        let mid = low + (high - low) / 2;
        if f.load(METADATA - mid).is_ok() {
            high = mid
        } else {
            low = mid + 1
        }
    }
    let loaded = f.load(METADATA - low).unwrap();
    revalidate(&loaded, &f.context(), loaded.metadata_bytes()).unwrap();
    let error = reject(f.load(METADATA - low + 1));
    assert_eq!(
        error.diagnostics[0].code, "E_LIMIT",
        "{:?}",
        error.diagnostics
    );
}

#[test]
fn standard_readback_rejects_replaced_file_and_root_after_comparison() {
    for replace_root in [false, true] {
        let f = Fixture::new(true);
        let package = f.update().unwrap();
        let mut changed = false;
        let result = standard_unchanged_with(&package, &f.context(), |path| {
            if changed {
                return;
            }
            changed = true;
            if replace_root {
                fs::rename(f.root.join("standard"), f.root.join("old-standard")).unwrap();
                fs::create_dir(f.root.join("standard")).unwrap();
            } else {
                let path = f.root.join("standard").join(path);
                let content = fs::read(&path).unwrap();
                let replacement = path.with_extension("replacement");
                fs::write(&replacement, content).unwrap();
                fs::rename(replacement, path).unwrap();
            }
        });
        assert!(changed);
        assert!(result.is_err());
    }
}
