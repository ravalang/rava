use super::*;
use crate::configuration_inputs::{
    HostCatalogSelection, ObjectLocation, ObjectLocations,
    native_plan::{NativeLocation, NativeLocations},
    tests::Fixture,
};
use rava_source::configuration::{
    BuildProfile, CatalogAllowance, ConfigurationSelection, ObjectKind,
};
use sha2::{Digest as _, Sha256};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};

pub(in crate::configuration_inputs) mod catalog;

pub(super) fn payloads(
    fixture: &Fixture,
    catalog: &CheckedToolchainCatalog,
    common: bool,
) -> NativeLocations {
    let common_root = fixture.root.join("native café inputs 🌱");
    let mut rows = Vec::new();
    for (i, object) in catalog.record().objects.iter().enumerate() {
        if !matches!(
            object.kind,
            ObjectKind::Artifact | ObjectKind::NativeTool | ObjectKind::ToolData
        ) {
            continue;
        }
        let root = if common {
            common_root.clone()
        } else {
            fixture.root.join(format!("inventory {i}"))
        };
        fs::create_dir_all(&root).unwrap();
        for file in inventory_files(catalog, &object.digest) {
            let path = root.join(&file.path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let bytes = format!("fixture payload for {}", file.path).into_bytes();
            assert_eq!(bytes.len() as u64, file.length);
            assert!(digest_matches(&Sha256::digest(&bytes), &file.digest));
            fs::write(&path, bytes).unwrap();
            fs::set_permissions(
                &path,
                fs::Permissions::from_mode(if file.executable { 0o750 } else { 0o640 }),
            )
            .unwrap();
        }
        rows.push(NativeLocation {
            inventory: object.digest.clone(),
            root,
        });
    }
    NativeLocations::from_rows(rows)
}
pub(super) fn configuration(
    catalog: &std::sync::Arc<CheckedToolchainCatalog>,
    target: &str,
) -> rava_source::configuration::CheckedConfiguration {
    catalog
        .select(
            ConfigurationSelection {
                root_configuration: None,
                root_features: &[],
                target,
                profile: BuildProfile::Development,
            },
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap()
}
fn path(observed: &ObservedNativeFiles<'_>, index: usize) -> PathBuf {
    let row = &observed.files[index];
    observed.roots[row.root].canonical.join(&row.expected.path)
}

#[test]
fn selected_native_files_are_observed_on_both_profiles_without_execution() {
    for target in ["aarch64-apple-darwin", "aarch64-unknown-linux-gnu"] {
        let fixture = Fixture::new();
        let catalog = fixture.load(CatalogAllowance::default()).unwrap();
        let config = configuration(&catalog, target);
        let locations = payloads(&fixture, &catalog, true);
        let stage = fixture.root.join("no-stage-created");
        let plan =
            BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
        let mut observed = ObservedNativeFiles::observe(&plan, MAX_CONFIGURATION_BYTES).unwrap();
        assert!(std::ptr::eq(observed.plan(), &plan));
        assert!(!stage.exists());
        assert!(observed.inventory_count() >= 7);
        assert!(observed.unique_file_count() > 0);
        let all = observed
            .roots
            .iter()
            .map(|root| inventory_files(&catalog, root.inventory).len())
            .sum::<usize>();
        assert!(
            observed.unique_file_count() < all,
            "tool and loader files share physical rows"
        );
        let unused = &locations.rows()[0].root;
        fs::remove_file(unused.join("bin/rava")).unwrap();
        observed.revalidate_files().unwrap();
        assert!(
            !stage.exists(),
            "inventoried cc fixture has no executable format"
        );
    }
}

#[test]
fn native_observation_preserves_explicit_root_alias_and_rejects_retargeting() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = configuration(&catalog, "aarch64-apple-darwin");
    let ordinary = payloads(&fixture, &catalog, true);
    let alias = fixture.root.join("selected inputs");
    symlink(&ordinary.rows()[0].root, &alias).unwrap();
    let locations = NativeLocations::from_rows(
        ordinary
            .rows()
            .iter()
            .enumerate()
            .map(|(i, row)| NativeLocation {
                inventory: row.inventory.clone(),
                root: if i % 2 == 0 {
                    alias.clone()
                } else {
                    row.root.clone()
                },
            })
            .collect(),
    );
    let stage = fixture.root.join("stage");
    let plan = BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
    let mut observed = ObservedNativeFiles::observe(&plan, MAX_CONFIGURATION_BYTES).unwrap();
    observed.revalidate_files().unwrap();
    fs::remove_file(&alias).unwrap();
    let replacement = fixture.root.join("replacement");
    fs::create_dir(&replacement).unwrap();
    symlink(&replacement, &alias).unwrap();
    assert!(matches!(
        observed.revalidate_files(),
        Err(LoadError::Changed)
    ));
}

#[test]
fn native_observation_rejects_bytes_permissions_identity_and_path_changes() {
    for case in 0..11 {
        let fixture = Fixture::new();
        let catalog = fixture.load(CatalogAllowance::default()).unwrap();
        let config = configuration(&catalog, "aarch64-unknown-linux-gnu");
        let locations = payloads(&fixture, &catalog, false);
        let stage = fixture.root.join("stage");
        let plan =
            BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
        let mut observed = ObservedNativeFiles::observe(&plan, MAX_CONFIGURATION_BYTES).unwrap();
        let file = path(&observed, 0);
        match case {
            0 => {
                let mut bytes = fs::read(&file).unwrap();
                bytes[0] ^= 1;
                fs::write(&file, bytes).unwrap();
            }
            1 => {
                fs::write(&file, "short").unwrap();
            }
            2 => {
                let mode = fs::metadata(&file).unwrap().mode();
                fs::set_permissions(&file, fs::Permissions::from_mode(mode ^ 0o010)).unwrap();
            }
            3 => {
                let moved = file.with_extension("old");
                fs::rename(&file, &moved).unwrap();
                fs::copy(moved, &file).unwrap();
            }
            4 => {
                let moved = file.with_extension("old");
                fs::rename(&file, &moved).unwrap();
                symlink(&moved, &file).unwrap();
            }
            5 => {
                let parent = file.parent().unwrap();
                fs::rename(parent, parent.with_extension("old")).unwrap();
                fs::create_dir(parent).unwrap();
            }
            6 => {
                fs::remove_file(&file).unwrap();
            }
            7 => {
                let root = &observed.roots[observed.files[0].root].canonical;
                fs::rename(root, root.with_extension("old")).unwrap();
                fs::create_dir(root).unwrap();
            }
            8 => {
                let parent = file.parent().unwrap();
                let moved = parent.with_extension("old");
                fs::rename(parent, &moved).unwrap();
                symlink(&moved, parent).unwrap();
            }
            9 => {
                let mode = fs::metadata(&file).unwrap().mode();
                fs::set_permissions(&file, fs::Permissions::from_mode(mode ^ 0o020)).unwrap();
            }
            _ => {
                fs::hard_link(&file, file.with_extension("second-link")).unwrap();
            }
        }
        assert!(observed.revalidate_files().is_err(), "case {case}");
    }
}

#[test]
fn native_files_missing_inputs_and_post_hash_mutation_are_refused() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = configuration(&catalog, "aarch64-apple-darwin");
    let locations = payloads(&fixture, &catalog, true);
    let stage = fixture.root.join("stage");
    let plan = BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
    let observed = ObservedNativeFiles::observe(&plan, MAX_CONFIGURATION_BYTES).unwrap();
    let file = path(&observed, 0);
    drop(observed);
    let result = ObservedNativeFiles::observe_with(
        &plan,
        MAX_CONFIGURATION_BYTES,
        MAX_HASH_BYTES,
        &mut |index| {
            if index == 0 {
                let bytes = fs::read(&file).unwrap();
                fs::write(&file, bytes).unwrap();
            }
        },
    );
    assert!(matches!(result, Err(LoadError::Changed)));
    fs::remove_file(&file).unwrap();
    assert!(matches!(
        ObservedNativeFiles::observe(&plan, MAX_CONFIGURATION_BYTES),
        Err(LoadError::InputsMissing)
    ));
    let mut buffer = Ledger {
        used: 0,
        maximum: MAX_CONFIGURATION_BYTES,
        resource: "test",
    };
    let required = selected(&plan, &mut buffer).unwrap();
    let excluded = required
        .iter()
        .find(|digest| {
            catalog
                .tool_data(digest)
                .is_some_and(|data| data.files.is_empty())
        })
        .unwrap();
    let reduced = NativeLocations::from_rows(
        locations
            .rows()
            .iter()
            .filter(|row| &row.inventory != *excluded)
            .map(|row| NativeLocation {
                inventory: row.inventory.clone(),
                root: row.root.clone(),
            })
            .collect(),
    );
    let plan = BoundNativePlan::bind(&config, &reduced, &stage, MAX_CONFIGURATION_BYTES);
    if let Ok(plan) = plan {
        assert!(matches!(
            ObservedNativeFiles::observe(&plan, MAX_CONFIGURATION_BYTES),
            Err(LoadError::InputsMissing)
        ));
    } else {
        assert!(matches!(plan, Err(LoadError::InputsMissing)));
    }
}

#[test]
fn native_files_exact_metadata_and_hash_work_limits_cover_unique_physical_bytes() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = configuration(&catalog, "aarch64-apple-darwin");
    let locations = payloads(&fixture, &catalog, true);
    let stage = fixture.root.join("stage");
    let plan = BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
    let observed = ObservedNativeFiles::observe(&plan, MAX_CONFIGURATION_BYTES).unwrap();
    let minimum = observed.metadata_bytes() + READ_BYTES + PATH_SCRATCH;
    let work = observed.files.iter().map(|row| row.expected.length).sum();
    let receipt = observed.metadata_bytes();
    drop(observed);
    let mut exact = ObservedNativeFiles::observe_with(&plan, minimum, work, &mut |_| {}).unwrap();
    assert_eq!(exact.metadata_bytes(), receipt);
    exact.revalidate_files().unwrap();
    for (allowance, bytes) in [(minimum - 1, work), (minimum, work - 1)] {
        assert!(
            matches!(ObservedNativeFiles::observe_with(&plan, allowance, bytes, &mut |_| {}), Err(LoadError::Configuration(error)) if error.kind == rava_source::configuration::ConfigurationErrorKind::Limit)
        );
    }
}

#[test]
fn physical_path_order_includes_root_separator_and_complete_component_bytes() {
    let examples = [
        ("/", "usr/lib/input"),
        ("/usr", "lib/input"),
        ("/usr/lib", "input"),
    ];
    for (root, path) in examples {
        assert_eq!(
            physical_path(Path::new(root), path).collect::<Vec<_>>(),
            b"/usr/lib/input"
        );
    }
    assert_eq!(
        physical_path(Path::new("/a"), "b").cmp(physical_path(Path::new("/ab"), "c")),
        Ordering::Less
    );
    assert_eq!(
        physical_path(Path::new("/a"), "b/c").cmp(physical_path(Path::new("/a/b"), "c")),
        Ordering::Equal
    );
    let digest = Digest::parse(&crate::hash(b"x")).unwrap();
    let file = |path, length, executable| InventoryFile {
        path: String::from(path),
        length,
        digest: digest.clone(),
        executable,
    };
    assert!(same_requirement(&file("a", 1, false), &file("b", 1, false)));
    assert!(!same_requirement(
        &file("a", 1, false),
        &file("b", 2, false)
    ));
    assert!(!same_requirement(&file("a", 1, false), &file("b", 1, true)));
}

fn common_bindings(fixture: &Fixture, catalog: &CheckedToolchainCatalog) -> NativeLocations {
    let root = fixture.root.join("native café inputs 🌱");
    fs::create_dir_all(&root).unwrap();
    NativeLocations::from_rows(
        catalog
            .record()
            .objects
            .iter()
            .filter(|object| {
                matches!(
                    object.kind,
                    ObjectKind::Artifact | ObjectKind::NativeTool | ObjectKind::ToolData
                )
            })
            .map(|object| NativeLocation {
                inventory: object.digest.clone(),
                root: root.clone(),
            })
            .collect(),
    )
}

#[test]
fn conflicting_admitted_inventories_for_one_physical_path_are_rejected_before_reading() {
    for field in ["digest", "length", "executable"] {
        let mut fixture = Fixture::new();
        catalog::rewrite(&mut fixture, |value| {
            if value["schema"] == "rava.tool-data-inventory" && value["role"] == "startup" {
                let file = &mut value["files"][0];
                file["path"] = "bin/cc".into();
                file["length"] = 26.into();
                file["digest"] = crate::hash(b"fixture payload for bin/cc").into();
                file["executable"] = true.into();
                file[field] = match field {
                    "digest" => crate::hash(b"different bytes").into(),
                    "length" => 27.into(),
                    _ => false.into(),
                };
            }
        });
        let catalog = fixture.load(CatalogAllowance::default()).unwrap();
        let config = configuration(&catalog, "aarch64-apple-darwin");
        let locations = common_bindings(&fixture, &catalog);
        let stage = fixture.root.join("stage");
        let plan =
            BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
        assert!(
            matches!(
                ObservedNativeFiles::observe(&plan, MAX_CONFIGURATION_BYTES),
                Err(LoadError::Invalid(
                    "one physical native input has conflicting inventories"
                ))
            ),
            "{field}"
        );
    }
}

#[test]
fn many_repeated_inventory_references_retain_one_selected_object_each() {
    let mut fixture = Fixture::new();
    catalog::rewrite(&mut fixture, |value| {
        if value["schema"] == "rava.native-tool-inventory" {
            let rows = value["data"].as_array_mut().unwrap();
            let inventory = rows[0]["inventory"].clone();
            for index in rows.len()..MAX_OBJECTS {
                rows.push(serde_json::json!({"key":format!("repeated-{index:04}"), "inventory":inventory}));
            }
            rows.sort_unstable_by(|a, b| a["key"].as_str().cmp(&b["key"].as_str()));
        }
    });
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = configuration(&catalog, "aarch64-apple-darwin");
    let locations = payloads(&fixture, &catalog, true);
    let stage = fixture.root.join("stage");
    let plan = BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
    let observed = ObservedNativeFiles::observe(&plan, MAX_CONFIGURATION_BYTES).unwrap();
    assert!(observed.inventory_count() < 16);
}

#[test]
fn file_hashing_reads_all_chunks_and_refuses_fifo_replacements() {
    let mut fixture = Fixture::new();
    let original = fixture.load(CatalogAllowance::default()).unwrap();
    let original_locations = payloads(&fixture, &original, true);
    let root = original_locations.rows()[0].root.clone();
    let payload = vec![0x53; READ_BYTES * 2 + 7];
    catalog::rewrite(&mut fixture, |value| {
        if value["schema"] == "rava.tool-data-inventory" && value["role"] == "startup" {
            value["files"][0]["length"] = payload.len().into();
            value["files"][0]["digest"] = crate::hash(&payload).into();
        }
    });
    fs::write(root.join("lib/startup"), &payload).unwrap();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = configuration(&catalog, "aarch64-apple-darwin");
    let locations = common_bindings(&fixture, &catalog);
    let stage = fixture.root.join("stage");
    let plan = BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
    let mut observed = ObservedNativeFiles::observe(&plan, MAX_CONFIGURATION_BYTES).unwrap();
    let file = root.join("lib/startup");
    let mut changed = payload.clone();
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&file, changed).unwrap();
    assert!(matches!(
        ObservedNativeFiles::observe(&plan, MAX_CONFIGURATION_BYTES),
        Err(LoadError::Changed)
    ));
    fs::remove_file(&file).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&file)
            .status()
            .unwrap()
            .success()
    );
    let start = std::time::Instant::now();
    assert!(observed.revalidate_files().is_err());
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
}

/// One way to damage a verified record, given its path and original bytes.
type Damage = dyn Fn(&Path, &[u8]);

/// Observe `plan` with verified records in `cache`; returns the observation
/// result and how many files were read and hashed.
fn observe_counting<'a>(
    plan: &'a BoundNativePlan<'a>,
    cache: &VerifiedCache,
) -> (Result<ObservedNativeFiles<'a>, LoadError>, usize) {
    let mut reads = 0;
    let result = ObservedNativeFiles::observe_verified(
        plan,
        MAX_CONFIGURATION_BYTES,
        MAX_HASH_BYTES,
        &mut |_| reads += 1,
        Some(cache),
        None,
    );
    (result, reads)
}

#[test]
fn a_second_observation_reads_no_unchanged_file() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = configuration(&catalog, "aarch64-apple-darwin");
    let locations = payloads(&fixture, &catalog, false);
    let stage = fixture.root.join("stage");
    let plan = BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
    let cache = VerifiedCache::at(fixture.root.join("verified")).unwrap();
    let (first, reads) = observe_counting(&plan, &cache);
    let files = first.unwrap().unique_file_count();
    assert!(files > 0);
    assert_eq!(reads, files);
    let (second, reads) = observe_counting(&plan, &cache);
    let mut second = second.unwrap();
    assert_eq!(reads, 0);
    second.revalidate_files().unwrap();
    // Without records every file is hashed again.
    let mut reads = 0;
    ObservedNativeFiles::observe_with(&plan, MAX_CONFIGURATION_BYTES, MAX_HASH_BYTES, &mut |_| {
        reads += 1
    })
    .unwrap();
    assert_eq!(reads, files);
}

#[test]
fn any_identity_change_hashes_again_and_wrong_bytes_are_refused() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = configuration(&catalog, "aarch64-apple-darwin");
    let locations = payloads(&fixture, &catalog, false);
    let stage = fixture.root.join("stage");
    let plan = BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
    let cache = VerifiedCache::at(fixture.root.join("verified")).unwrap();
    let (observed, _) = observe_counting(&plan, &cache);
    let file = path(&observed.unwrap(), 0);
    // A permission change alone hashes the file again and keeps it verified.
    let mode = fs::metadata(&file).unwrap().mode();
    fs::set_permissions(&file, fs::Permissions::from_mode(mode ^ 0o004)).unwrap();
    let (observed, reads) = observe_counting(&plan, &cache);
    observed.unwrap();
    assert_eq!(reads, 1);
    assert_eq!(observe_counting(&plan, &cache).1, 0);
    // Same length, modification time restored: the change time still moves,
    // so the bytes are hashed and the wrong digest is refused.
    let modified = fs::metadata(&file).unwrap().modified().unwrap();
    let mut bytes = fs::read(&file).unwrap();
    bytes[0] ^= 1;
    fs::write(&file, &bytes).unwrap();
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), modified);
    let (observed, reads) = observe_counting(&plan, &cache);
    assert!(matches!(observed, Err(LoadError::Changed)));
    assert_eq!(reads, 1);
}

#[test]
fn malformed_foreign_and_other_records_are_ignored() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let config = configuration(&catalog, "aarch64-apple-darwin");
    let locations = payloads(&fixture, &catalog, true);
    let stage = fixture.root.join("stage");
    let plan = BoundNativePlan::bind(&config, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
    let directory = fixture.root.join("verified");
    let cache = VerifiedCache::at(directory.clone()).unwrap();
    let (observed, files) = observe_counting(&plan, &cache);
    let observed = observed.unwrap();
    let records: Vec<PathBuf> = observed
        .roots
        .iter()
        .map(|root| directory.join(format!("{}.json", root.inventory.as_str())))
        .filter(|record| record.exists())
        .collect();
    assert!(!records.is_empty());
    drop(observed);
    let originals: Vec<Vec<u8>> = records
        .iter()
        .map(|record| fs::read(record).unwrap())
        .collect();
    let restore = || {
        for (record, bytes) in records.iter().zip(&originals) {
            let _ = fs::remove_file(record);
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(record)
                .unwrap();
            std::io::Write::write_all(&mut file, bytes).unwrap();
        }
    };
    assert_eq!(observe_counting(&plan, &cache).1, 0);
    let damage: [&Damage; 5] = [
        &|record, _| fs::write(record, b"not json").unwrap(),
        &|record, _| fs::set_permissions(record, fs::Permissions::from_mode(0o644)).unwrap(),
        &|record, bytes| {
            let text = String::from_utf8(bytes.to_vec()).unwrap();
            fs::write(
                record,
                text.replace("rava.native-observations", "rava.other"),
            )
            .unwrap();
        },
        &|record, bytes| {
            let text = String::from_utf8(bytes.to_vec()).unwrap();
            fs::write(
                record,
                text.replacen("\"root\":\"", "\"root\":\"/elsewhere", 1),
            )
            .unwrap();
        },
        &|record, _| {
            let target = record.with_extension("target");
            fs::rename(record, &target).unwrap();
            symlink(&target, record).unwrap();
        },
    ];
    for (case, damaged) in damage.iter().enumerate() {
        for (record, bytes) in records.iter().zip(&originals) {
            damaged(record, bytes);
        }
        let (observed, reads) = observe_counting(&plan, &cache);
        observed.unwrap();
        assert_eq!(reads, files, "case {case}");
        restore();
    }
}

#[test]
fn shared_cache_files_keep_their_verification_only_by_uuid_os_build_and_length() {
    let mut header = [0u8; verified::CACHE_HEADER_BYTES];
    header[..16].copy_from_slice(b"dyld_v1  arm64e\0");
    header[88..104].copy_from_slice(&[0xab; 16]);
    let uuid = "ab".repeat(16);
    assert_eq!(
        verified::header_uuid(&header).as_deref(),
        Some(uuid.as_str())
    );
    let fixture = Fixture::new();
    let sample = fixture.root.join("sample");
    fs::write(&sample, b"x").unwrap();
    let identity = FileIdentity::new(&fs::metadata(&sample).unwrap());
    let digest = Digest::parse(&"0".repeat(64)).unwrap();
    let previous = VerifiedFile::new(
        "System/Volumes/Preboot/Cryptexes/OS/System/Library/dyld/dyld_shared_cache_arm64e.01",
        &digest,
        identity,
        Some(SharedCache {
            uuid: uuid.clone(),
            os_build: "25A100".into(),
        }),
    );
    let length = identity.length;
    assert!(same_shared_cache(
        &previous,
        length,
        &header,
        Some("25A100")
    ));
    assert!(!same_shared_cache(
        &previous,
        length,
        &header,
        Some("25A101")
    ));
    assert!(!same_shared_cache(&previous, length, &header, None));
    assert!(!same_shared_cache(
        &previous,
        length + 1,
        &header,
        Some("25A100")
    ));
    let mut other = header;
    other[100] ^= 1;
    assert!(!same_shared_cache(
        &previous,
        length,
        &other,
        Some("25A100")
    ));
    let mut absent = header;
    absent[88..104].fill(0);
    assert!(verified::header_uuid(&absent).is_none());
    let mut foreign = header;
    foreign[..4].copy_from_slice(b"\x7fELF");
    assert!(!same_shared_cache(
        &previous,
        length,
        &foreign,
        Some("25A100")
    ));
    let unrecorded = VerifiedFile::new(&previous.path, &digest, identity, None);
    assert!(!same_shared_cache(
        &unrecorded,
        length,
        &header,
        Some("25A100")
    ));
    // Only root-owned files in the sealed location qualify; a user's file at
    // the same relative path under the sealed root does not.
    let sealed = SealedCaches {
        root: fixture.root.clone(),
        os_build: Some("25A100".into()),
    };
    let user_file = fs::metadata(&sample).unwrap();
    assert!(!sealed.holds(&fixture.root, &previous.path, &user_file));
    let host = Path::new("/").join(&previous.path);
    if let Ok(metadata) = fs::metadata(&host) {
        let real = SealedCaches {
            root: PathBuf::from("/"),
            os_build: None,
        };
        assert!(real.holds(Path::new("/"), &previous.path, &metadata));
        assert!(!real.holds(&fixture.root, &previous.path, &metadata));
        assert!(!real.holds(
            Path::new("/"),
            "System/Volumes/Preboot/Cryptexes/OS/System/Library/dyld/nested/dyld_shared_cache_arm64e",
            &metadata
        ));
        assert!(!real.holds(Path::new("/"), "usr/lib/libSystem.B.dylib", &metadata));
        let mut raw = [0u8; verified::CACHE_HEADER_BYTES];
        assert!(read_header(&fs::File::open(&host).unwrap(), &mut raw));
        assert!(verified::header_uuid(&raw).is_some());
    }
}
