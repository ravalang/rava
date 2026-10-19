//! Release-matched standard-library identity and immutable delivery payload.
#![deny(unsafe_code)]
#![recursion_limit = "256"]
use std::{io, path::Path};
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod payload_fs;

/// One release payload file, relative to the selected standard-library root.
pub struct PayloadFile {
    pub path: &'static str,
    pub bytes: &'static [u8],
}

include!(concat!(env!("OUT_DIR"), "/identity.rs"));

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Stage the complete matching payload into a new directory. Existing paths are
/// preserved; a partially written directory remains inspectable on failure.
pub fn write_payload(root: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let directory = payload_fs::Directory::create(root)?;
        for item in PAYLOAD_FILES {
            directory.write_new(Path::new(item.path), item.bytes)?;
        }
        check_directory(&directory)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = root;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "payload delivery requires macOS or Linux",
        ))
    }
}

/// Verify the exact inventory and compiled bytes through one pinned directory.
pub fn check_payload(root: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        check_directory(&payload_fs::Directory::open(root)?)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = root;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "payload verification requires macOS or Linux",
        ))
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn check_directory(directory: &payload_fs::Directory) -> io::Result<()> {
    use std::{collections::BTreeSet, path::PathBuf};
    let expected = PAYLOAD_FILES
        .iter()
        .flat_map(|item| {
            Path::new(item.path)
                .ancestors()
                .filter(|p| !p.as_os_str().is_empty())
                .map(PathBuf::from)
                .collect::<Vec<_>>()
        })
        .collect::<BTreeSet<_>>();
    // Include directories in the work bound, including unexpected empty trees.
    let limit = expected.len();
    if directory.inventory(limit)? != expected {
        return Err(invalid("standard-library payload inventory differs"));
    }
    for item in PAYLOAD_FILES {
        if directory.read(Path::new(item.path), item.bytes.len())? != item.bytes {
            return Err(invalid(format!("payload bytes differ: {}", item.path)));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../build_support.rs"]
mod build_support;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::{fs, path::PathBuf};

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            Self::new_in(&std::env::temp_dir())
        }
        fn new_in(parent: &Path) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = parent.join(format!(
                "rava-stdlib-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    #[test]
    fn canonical_identity_bytes_are_portable_and_exact() {
        assert_eq!(
            build_support::canonical(&json!({"z":[1,true,null],"a":"é😀\n"})),
            b"{\"a\":\"\\u00e9\\ud83d\\ude00\\n\",\"z\":[1,true,null]}\n"
        );
        assert_eq!(build_support::digest(CATALOG_BYTES), BUNDLE_DIGEST);
        assert_eq!(build_support::digest(BRIDGE_BYTES), BRIDGE_DIGEST);
        assert_eq!(
            build_support::digest(COMPILER_IDENTITY_BYTES),
            COMPILER_DIGEST
        );
        assert_eq!(
            build_support::digest(CORE_CATALOG_IDENTITY_BYTES),
            CORE_CATALOG_DIGEST
        );
        assert_eq!(
            BRIDGE_SYMBOL,
            format!("rava_standard_bridge_{BRIDGE_DIGEST}")
        );
    }
    #[test]
    fn source_identity_preimages_are_retained_in_the_exact_payload() {
        let information = build_support::value(IDENTITY_JSON.as_bytes());
        for (path, bytes, digest) in [
            (
                "identity/compiler-sources.json",
                COMPILER_IDENTITY_BYTES,
                COMPILER_DIGEST,
            ),
            (
                "identity/core-catalog.json",
                CORE_CATALOG_IDENTITY_BYTES,
                CORE_CATALOG_DIGEST,
            ),
        ] {
            let value = build_support::value(bytes);
            build_support::fields(&value, &["schema", "sources"]);
            assert_eq!(value["schema"], 1);
            assert!(!value["sources"].as_array().unwrap().is_empty());
            assert_eq!(build_support::canonical(&value), bytes);
            assert_eq!(
                PAYLOAD_FILES
                    .iter()
                    .find(|file| file.path == path)
                    .unwrap()
                    .bytes,
                bytes
            );
            let row = information["payload"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["path"] == path)
                .unwrap();
            assert_eq!(row["bytes"], bytes.len());
            assert_eq!(row["sha256"], digest);
        }
    }
    #[test]
    fn payload_roundtrip_preserves_existing_targets_and_rejects_tampering() {
        let directory = Directory::new();
        let root = directory.0.join("library");
        write_payload(&root).unwrap();
        check_payload(&root).unwrap();
        assert!(write_payload(&root).is_err());
        let source = root.join("Rava/String.rava");
        fs::write(&source, b"changed source").unwrap();
        assert!(check_payload(&root).is_err());
        fs::write(
            &source,
            PAYLOAD_FILES
                .iter()
                .find(|p| p.path == "Rava/String.rava")
                .unwrap()
                .bytes,
        )
        .unwrap();
        fs::write(root.join("extra.rava"), b"extra").unwrap();
        assert!(check_payload(&root).is_err());
    }
    #[test]
    fn strict_generator_inputs_reject_duplicate_keys_unknown_fields_and_bad_paths() {
        use std::panic::catch_unwind;
        for invalid in [
            br#"{"schema":1,"schema":1}"#.as_slice(),
            br#"{"count":1.0}"#,
        ] {
            assert!(catch_unwind(|| build_support::value(invalid)).is_err());
        }
        assert!(
            catch_unwind(|| build_support::fields(&json!({"schema":1,"extra":2}), &["schema"]))
                .is_err()
        );
        for path in [
            "",
            "/outside",
            "../outside",
            "Rava//String.rava",
            "Rava/./String.rava",
            "Rava\\String.rava",
            "Rava/\0source",
        ] {
            assert!(!build_support::relative(path));
        }
        let good = build_support::value(include_bytes!("../../../stdlib/bridge-signatures.json"));
        build_support::signatures(&good);
        // Rava.Random: an operation with a parameter and a record with two fields.
        let random = good["modules"]
            .as_array()
            .unwrap()
            .iter()
            .position(|module| module["module"] == "Rava.Random")
            .unwrap();
        let mut changed = good.clone();
        changed["modules"][random]["operations"][0]["parameters"][0]["extra"] = json!(true);
        assert!(catch_unwind(|| build_support::signatures(&changed)).is_err());
        let mut changed = good;
        changed["modules"][random]["types"][0]["fields"][1] =
            changed["modules"][random]["types"][0]["fields"][0].clone();
        assert!(catch_unwind(|| build_support::signatures(&changed)).is_err());
        assert!(
            catch_unwind(|| build_support::identity_row(
                &json!({"bytes":true,"sha256":"0".repeat(64),"url":"https://example.test"})
            ))
            .is_err()
        );
    }

    #[test]
    fn bridge_schema_two_requires_every_exact_operation_descriptor() {
        let good = build_support::value(include_bytes!("../../../stdlib/bridge-signatures.json"));
        build_support::signatures(&good);
        let mut checked = 0;
        for (module, row) in good["modules"].as_array().unwrap().iter().enumerate() {
            for operation in 0..row["operations"].as_array().unwrap().len() {
                // These replacements remain well-formed, closed types and names.
                // Structural validation alone admitted them, including 133 -> Bool.
                for member in ["result", "name", "parameter label", "parameter type"] {
                    let mut changed = good.clone();
                    let op = &mut changed["modules"][module]["operations"][operation];
                    if member.starts_with("parameter")
                        && op["parameters"].as_array().unwrap().is_empty()
                    {
                        op["parameters"] = json!([{ "label": "changed", "type": "Bool" }]);
                    }
                    match member {
                        // A kernel that answers a Bool is given an Int instead.
                        "result" => {
                            op["result"] = json!(if op["result"] == "Bool" {
                                "Int"
                            } else {
                                "Bool"
                            })
                        }
                        "name" => {
                            op["name"] = json!("changed operation");
                            let domain = row["module"]
                                .as_str()
                                .unwrap()
                                .strip_prefix("Rava.")
                                .unwrap();
                            op["intrinsic"] = json!(format!(
                                "_rava_{}_changed_operation",
                                domain.to_ascii_lowercase()
                            ));
                        }
                        "parameter label" => op["parameters"][0]["label"] = json!("changed"),
                        _ => op["parameters"][0]["type"] = json!("Bool"),
                    }
                    assert!(
                        std::panic::catch_unwind(|| build_support::signatures(&changed)).is_err(),
                        "accepted changed {member} in operation {}",
                        row["operations"][operation]["code"]
                    );
                }
                if row["operations"][operation]["parameters"]
                    .as_array()
                    .unwrap()
                    .len()
                    > 1
                {
                    let mut changed = good.clone();
                    changed["modules"][module]["operations"][operation]["parameters"]
                        .as_array_mut()
                        .unwrap()
                        .swap(0, 1);
                    assert_ne!(changed, good);
                    assert!(
                        std::panic::catch_unwind(|| build_support::signatures(&changed)).is_err()
                    );
                }
                checked += 1;
            }
        }
        assert_eq!(checked, 317);
    }

    #[test]
    fn bridge_schema_two_requires_exact_layouts_payloads_and_member_order() {
        let good = build_support::value(include_bytes!("../../../stdlib/bridge-signatures.json"));
        let mut checked = 0;
        for (module, row) in good["modules"].as_array().unwrap().iter().enumerate() {
            for (layout, original) in row["types"].as_array().unwrap().iter().enumerate() {
                let (member, ty) = match original["kind"].as_str().unwrap() {
                    "record" => ("fields", "type"),
                    "variant" => ("cases", "payload"),
                    _ => continue,
                };
                for changed_member in ["name", ty] {
                    let mut changed = good.clone();
                    changed["modules"][module]["types"][layout][member][0][changed_member] =
                        json!(if changed_member == "name" {
                            "Changed"
                        } else if original[member][0][changed_member] == "Bool" {
                            "Int"
                        } else {
                            "Bool"
                        });
                    assert_ne!(changed, good);
                    assert!(
                        std::panic::catch_unwind(|| build_support::signatures(&changed)).is_err()
                    );
                }
                if original[member].as_array().unwrap().len() > 1 {
                    let mut changed = good.clone();
                    changed["modules"][module]["types"][layout][member]
                        .as_array_mut()
                        .unwrap()
                        .swap(0, 1);
                    assert_ne!(changed, good);
                    assert!(
                        std::panic::catch_unwind(|| build_support::signatures(&changed)).is_err()
                    );
                }
                // Removal must fail even for a type which no private operation uses.
                let mut changed = good.clone();
                changed["modules"][module]["types"]
                    .as_array_mut()
                    .unwrap()
                    .remove(layout);
                assert!(std::panic::catch_unwind(|| build_support::signatures(&changed)).is_err());
                checked += 1;
            }
        }
        assert_eq!(checked, 164);
    }

    #[test]
    fn bridge_schema_two_keeps_arguments_binding_opaque_and_closed() {
        let good = build_support::value(include_bytes!("../../../stdlib/bridge-signatures.json"));
        for replacement in [
            json!({"kind": "opaque", "name": "Rava.Arguments.Arguments", "binding": "OtherArguments"}),
            json!({"kind": "record", "name": "Rava.Arguments.Arguments", "fields": [{"name": "values", "type": "List<Bytes>"}]}),
            json!({"kind": "variant", "name": "Rava.Arguments.Arguments", "cases": [{"name": "Arguments", "payload": "List<Bytes>"}]}),
        ] {
            let mut changed = good.clone();
            changed["modules"][0]["types"][1] = replacement;
            assert!(std::panic::catch_unwind(|| build_support::signatures(&changed)).is_err());
        }
    }
    #[cfg(unix)]
    #[test]
    fn pinned_payload_directory_survives_rename_and_rejects_interior_substitution() {
        use std::os::unix::fs::symlink;
        let directory = Directory::new();
        let root = directory.0.join("library");
        write_payload(&root).unwrap();
        let pinned = payload_fs::Directory::open(&root).unwrap();
        let moved = directory.0.join("moved");
        fs::rename(&root, &moved).unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("sentinel"), b"untouched").unwrap();
        check_directory(&pinned).unwrap();
        assert!(check_payload(&root).is_err());
        let original = directory.0.join("sources");
        fs::rename(moved.join("Rava"), &original).unwrap();
        symlink(&original, moved.join("Rava")).unwrap();
        assert!(
            pinned
                .read(Path::new("Rava/String.rava"), 4 * 1024 * 1024)
                .is_err()
        );
        assert!(
            pinned
                .write_new(Path::new("Rava/escape"), b"changed")
                .is_err()
        );
        assert!(!original.join("escape").exists());
        assert!(
            pinned
                .read(Path::new("../sources/String.rava"), 4 * 1024 * 1024)
                .is_err()
        );
        assert_eq!(fs::read(root.join("sentinel")).unwrap(), b"untouched");
    }
    #[cfg(unix)]
    #[test]
    fn payload_rejects_special_files_oversized_inputs_and_extra_directories() {
        use std::os::unix::net::UnixListener;
        // Unix socket addresses are shorter than ordinary filesystem paths.
        // Keep the owned fixture short even when qualification uses a long TMPDIR.
        let directory = Directory::new_in(&fs::canonicalize("/tmp").unwrap());
        let root = directory.0.join("library");
        write_payload(&root).unwrap();
        let source = root.join("Rava/String.rava");
        let bytes = fs::read(&source).unwrap();
        fs::remove_file(&source).unwrap();
        let socket = UnixListener::bind(&source).unwrap();
        assert!(check_payload(&root).is_err());
        drop(socket);
        fs::remove_file(&source).unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&source)
                .status()
                .unwrap()
                .success()
        );
        assert!(check_payload(&root).is_err());
        fs::remove_file(&source).unwrap();
        fs::write(&source, [bytes.as_slice(), b" "].concat()).unwrap();
        assert!(check_payload(&root).is_err());
        fs::write(&source, bytes).unwrap();
        fs::create_dir(root.join("unlisted")).unwrap();
        assert!(check_payload(&root).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn payload_verification_rejects_directory_and_file_symlinks() {
        use std::os::unix::fs::symlink;
        let directory = Directory::new();
        let root = directory.0.join("library");
        write_payload(&root).unwrap();
        let source = root.join("Rava/String.rava");
        let original = directory.0.join("original.rava");
        fs::rename(&source, &original).unwrap();
        symlink(&original, &source).unwrap();
        assert!(check_payload(&root).is_err());
        let alias = directory.0.join("alias");
        symlink(&root, &alias).unwrap();
        assert!(check_payload(&alias).is_err());
    }
}
