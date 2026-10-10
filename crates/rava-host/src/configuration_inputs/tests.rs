use super::*;
#[path = "native_driver/tests.rs"]
mod native_driver;
#[path = "native_plan/tests.rs"]
mod native_invocation;
use rava_source::configuration::{ApprovedCatalogRow, BuildProfile, ConfigurationSelection};
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::symlink,
    sync::atomic::{AtomicU64, Ordering},
};

pub(super) struct Fixture {
    pub(super) root: PathBuf,
    pub(super) locations: ObjectLocations,
    pub(super) selected: HostCatalogSelection,
    pub(super) catalog: Value,
}
impl Fixture {
    pub(super) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-catalog-inputs-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        fs::create_dir(root.join("objects")).unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/configuration");
        let bytes = fs::read(source.join("catalog.json")).unwrap();
        fs::write(root.join("catalog.json"), &bytes).unwrap();
        let catalog: Value = serde_json::from_slice(&bytes).unwrap();
        let locations = ObjectLocations::from_rows(
            catalog["objects"]
                .as_array()
                .unwrap()
                .iter()
                .map(|object| {
                    let digest = Digest::parse(object["digest"].as_str().unwrap()).unwrap();
                    let path = root.join("objects").join(digest.as_str());
                    fs::copy(source.join("objects").join(digest.as_str()), &path).unwrap();
                    ObjectLocation { digest, path }
                })
                .collect(),
        );
        let selected = HostCatalogSelection::new(
            Digest::parse(&crate::hash(&bytes)).unwrap(),
            catalog["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| ApprovedCatalogRow {
                    target: row["target"].as_str().unwrap().into(),
                    profile: if row["profile"] == "development" {
                        BuildProfile::Development
                    } else {
                        BuildProfile::Release
                    },
                    qualification: Digest::parse(row["qualification"].as_str().unwrap()).unwrap(),
                })
                .collect(),
            MAX_CATALOG_BYTES,
        )
        .unwrap();
        Self {
            root,
            locations,
            selected,
            catalog,
        }
    }
    fn compiler(&self) -> CompilerIdentity<'_> {
        CompilerIdentity {
            release_version: self.catalog["release_version"].as_str().unwrap(),
            language_profile: self.catalog["language_profile"].as_str().unwrap(),
            compiler: self.catalog["compiler"].as_str().unwrap(),
            core_catalog: self.catalog["core_catalog"].as_str().unwrap(),
            private_bridge: self.catalog["private_bridge"].as_str().unwrap(),
            standard_bundle: self.catalog["expected_standard_bundle_digest"]
                .as_str()
                .unwrap(),
        }
    }
    pub(super) fn load(
        &self,
        allowance: CatalogAllowance,
    ) -> Result<Arc<CheckedToolchainCatalog>, LoadError> {
        load(
            &self.root.join("catalog.json"),
            &self.locations,
            &self.selected,
            self.compiler(),
            allowance,
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn retained_configuration_requires_approval_of_its_exact_profile_row() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let configuration = catalog
        .select(
            ConfigurationSelection {
                root_configuration: None,
                root_features: &[],
                target: "aarch64-apple-darwin",
                profile: BuildProfile::Release,
            },
            32 * 1024 * 1024,
        )
        .unwrap();
    let row = fixture.catalog["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["target"] == "aarch64-apple-darwin" && row["profile"] == "development")
        .unwrap();
    let development_only = HostCatalogSelection::new(
        catalog.digest().clone(),
        vec![ApprovedCatalogRow {
            target: "aarch64-apple-darwin".into(),
            profile: BuildProfile::Development,
            qualification: Digest::parse(row["qualification"].as_str().unwrap()).unwrap(),
        }],
        MAX_CATALOG_BYTES,
    )
    .unwrap();
    let path = fixture.root.join("catalog.json");
    let result = load_selected(
        CatalogBinding {
            catalog_path: &path,
            locations: &fixture.locations,
            selection: &development_only,
        },
        fixture.compiler(),
        RetainedConfiguration {
            catalog: catalog.digest(),
            canonical: configuration.canonical_bytes(),
            digest: configuration.digest(),
        },
        CatalogAllowance::default(),
        32 * 1024 * 1024,
    );
    assert!(matches!(
        result,
        Err(LoadError::Configuration(ConfigurationError {
            kind: ConfigurationErrorKind::Approval,
            ..
        }))
    ));
}

#[test]
fn retained_configuration_uses_exact_host_selection_and_shared_admission() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let configuration = catalog
        .select(
            ConfigurationSelection {
                root_configuration: None,
                root_features: &[],
                target: "aarch64-apple-darwin",
                profile: BuildProfile::Development,
            },
            32 * 1024 * 1024,
        )
        .unwrap();
    let path = fixture.root.join("catalog.json");
    let select = |expected_catalog: &Digest, bytes: &[u8], digest: &Digest, remaining| {
        load_selected(
            CatalogBinding {
                catalog_path: &path,
                locations: &fixture.locations,
                selection: &fixture.selected,
            },
            fixture.compiler(),
            RetainedConfiguration {
                catalog: expected_catalog,
                canonical: bytes,
                digest,
            },
            CatalogAllowance::default(),
            remaining,
        )
    };
    let mut low = 0;
    let mut high = 32 * 1024 * 1024;
    // Shared selection finds its exact construction peak without repeatedly
    // rereading the catalog; the wrapper reserves the additional Arc header.
    while low < high {
        let mid = low + (high - low) / 2;
        if catalog
            .select_canonical(configuration.canonical_bytes(), configuration.digest(), mid)
            .is_ok()
        {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    let exact = low + ARC_HEADER;
    assert!(
        select(
            catalog.digest(),
            configuration.canonical_bytes(),
            configuration.digest(),
            exact - 1
        )
        .is_err()
    );
    let restored = select(
        catalog.digest(),
        configuration.canonical_bytes(),
        configuration.digest(),
        exact,
    )
    .unwrap();
    assert_eq!(restored.canonical_bytes(), configuration.canonical_bytes());
    assert_eq!(restored.digest(), configuration.digest());
    let wrong = Digest::parse(&"f".repeat(64)).unwrap();
    assert!(matches!(
        select(
            catalog.digest(),
            configuration.canonical_bytes(),
            &wrong,
            exact
        ),
        Err(LoadError::Configuration(_))
    ));
    assert!(matches!(
        select(catalog.digest(), b"{}\n", configuration.digest(), exact),
        Err(LoadError::Configuration(_))
    ));
    fs::remove_file(&path).unwrap();
    assert!(matches!(
        select(
            &wrong,
            configuration.canonical_bytes(),
            configuration.digest(),
            exact
        ),
        Err(LoadError::Configuration(ConfigurationError {
            kind: ConfigurationErrorKind::Approval,
            ..
        }))
    ));
    assert!(matches!(
        select(
            catalog.digest(),
            configuration.canonical_bytes(),
            configuration.digest(),
            exact
        ),
        Err(LoadError::InputsMissing)
    ));
}
#[test]
fn selected_catalog_survives_location_removal_and_needs_only_record_objects() {
    let fixture = Fixture::new();
    // The fixture contains canonical objects only; native tool/artifact paths do
    // not exist on disk. Source checking admits their recorded inventories.
    assert!(!fixture.root.join("bin").exists());
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    fs::remove_dir_all(&fixture.root).unwrap();
    let configuration = catalog
        .select(
            ConfigurationSelection {
                root_configuration: None,
                root_features: &[],
                target: "aarch64-apple-darwin",
                profile: BuildProfile::Development,
            },
            32 * 1024 * 1024,
        )
        .unwrap();
    assert_eq!(
        configuration.catalog().digest(),
        fixture.selected.catalog_digest()
    );
}

#[test]
fn missing_selected_bytes_return_inputs_missing() {
    let fixture = Fixture::new();
    fs::remove_file(&fixture.locations.0[0].path).unwrap();
    assert!(matches!(
        fixture.load(CatalogAllowance::default()),
        Err(LoadError::InputsMissing)
    ));
    fs::remove_file(fixture.root.join("catalog.json")).unwrap();
    assert!(matches!(
        fixture.load(CatalogAllowance::default()),
        Err(LoadError::InputsMissing)
    ));
}

#[test]
fn expected_catalog_identity_is_checked_before_object_reads() {
    let fixture = Fixture::new();
    fs::write(fixture.root.join("catalog.json"), b"{}\n").unwrap();
    fs::remove_dir_all(fixture.root.join("objects")).unwrap();
    assert!(matches!(
        fixture.load(CatalogAllowance::default()),
        Err(LoadError::Configuration(_))
    ));
}

#[test]
fn object_digest_and_exact_location_inventory_are_checked() {
    let mut fixture = Fixture::new();
    let bytes = fs::read(&fixture.locations.0[0].path).unwrap();
    let mut changed = bytes.clone();
    changed[0] ^= 1;
    fs::write(&fixture.locations.0[0].path, &changed).unwrap();
    assert!(matches!(
        fixture.load(CatalogAllowance::default()),
        Err(LoadError::Configuration(_))
    ));
    fs::write(&fixture.locations.0[0].path, &bytes).unwrap();
    fixture.locations.0.swap(0, 1);
    assert!(matches!(
        fixture.load(CatalogAllowance::default()),
        Err(LoadError::Invalid(_))
    ));
    fixture.locations.0.swap(0, 1);
    fixture.locations.0.pop();
    assert!(matches!(
        fixture.load(CatalogAllowance::default()),
        Err(LoadError::Invalid(_))
    ));
}

#[test]
fn every_literal_path_component_refuses_symlinks() {
    let fixture = Fixture::new();
    let first = &fixture.locations.0[0].path;
    let moved = fixture.root.join("moved-object");
    fs::rename(first, &moved).unwrap();
    symlink(&moved, first).unwrap();
    assert!(fixture.load(CatalogAllowance::default()).is_err());
    fs::remove_file(first).unwrap();
    fs::rename(&moved, first).unwrap();
    fs::rename(
        fixture.root.join("objects"),
        fixture.root.join("moved-directory"),
    )
    .unwrap();
    symlink("moved-directory", fixture.root.join("objects")).unwrap();
    assert!(fixture.load(CatalogAllowance::default()).is_err());
    let alias = fixture.root.join("root-alias");
    symlink(&fixture.root, &alias).unwrap();
    assert!(
        load(
            &alias.join("catalog.json"),
            &fixture.locations,
            &fixture.selected,
            fixture.compiler(),
            CatalogAllowance::default()
        )
        .is_err()
    );
}

#[test]
fn combined_loading_peak_has_an_exact_boundary_and_counts_spare_location_capacity() {
    let mut fixture = Fixture::new();
    let (mut low, mut high) = (0, MAX_INVENTORY_BYTES);
    while low < high {
        let middle = low + (high - low) / 2;
        if fixture
            .load(CatalogAllowance {
                inventory: middle,
                evidence: MAX_EVIDENCE_BYTES,
            })
            .is_ok()
        {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    assert!(
        fixture
            .load(CatalogAllowance {
                inventory: low,
                evidence: MAX_EVIDENCE_BYTES
            })
            .is_ok()
    );
    assert!(
        fixture
            .load(CatalogAllowance {
                inventory: low - 1,
                evidence: MAX_EVIDENCE_BYTES
            })
            .is_err()
    );
    fixture.locations.0.reserve_exact(256);
    assert!(
        fixture
            .load(CatalogAllowance {
                inventory: low,
                evidence: MAX_EVIDENCE_BYTES
            })
            .is_err()
    );
    assert!(
        fixture
            .load(CatalogAllowance {
                inventory: MAX_INVENTORY_BYTES,
                evidence: 1
            })
            .is_err()
    );
}

#[test]
fn bounded_reader_rejects_length_mismatch_and_charges_arc_copy_peak() {
    let fixture = Fixture::new();
    let path = fixture.root.join("raw");
    fs::write(&path, b"abcdef").unwrap();
    let root = SourceDirectory::open(Path::new("/")).unwrap();
    let mut ledger = Ledger {
        used: 0,
        maximum: PATH_SCRATCH + 7 + 6 + ARC_HEADER,
        resource: "test read bytes",
    };
    assert!(matches!(
        read(&root, &path, Some(5), 100, &mut ledger),
        Err(LoadError::Changed)
    ));
    ledger.used = 0;
    let bytes = read(&root, &path, Some(6), 100, &mut ledger).unwrap();
    assert_eq!(&*bytes, b"abcdef");
    assert_eq!(ledger.used, 6 + ARC_HEADER);
    ledger.used = 0;
    ledger.maximum -= 1;
    assert!(read(&root, &path, Some(6), 100, &mut ledger).is_err());
    assert!(relative(Path::new("relative/path")).is_err());
    assert!(relative(Path::new("/tmp/../path")).is_err());
    assert!(relative(Path::new("/tmp//path")).is_err());
}

#[test]
fn same_bytes_at_a_replaced_path_reject_the_read() {
    let fixture = Fixture::new();
    let path = fixture.root.join("record");
    let replacement = fixture.root.join("replacement");
    fs::write(&path, b"same bytes").unwrap();
    fs::write(&replacement, b"same bytes").unwrap();
    let root = SourceDirectory::open(Path::new("/")).unwrap();
    let mut ledger = Ledger {
        used: 0,
        maximum: MAX_INVENTORY_BYTES,
        resource: "test read bytes",
    };
    assert!(matches!(
        read_observed(&root, &path, Some(10), 100, &mut ledger, || {
            fs::rename(&replacement, &path).unwrap();
        }),
        Err(LoadError::Changed)
    ));
}
