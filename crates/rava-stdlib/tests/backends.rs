//! Bundled backends match their admission records (Design 112, decision 5 and
//! implementation notes): a changed version, checksum, feature set or locked
//! closure fails until stdlib/backends.json is renewed.
use serde_json::Value;
use sha2::Digest;
use std::{collections::BTreeSet, fs, path::Path};

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// The days since 1970-01-01 of a `YYYY-MM-DD` date.
fn days(date: &str) -> i64 {
    let parts: Vec<i64> = date.split('-').map(|part| part.parse().unwrap()).collect();
    let (year, month, day) = (parts[0], parts[1], parts[2]);
    assert!(
        (1..=12).contains(&month) && (1..=31).contains(&day),
        "{date}"
    );
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_era_days - 719_468
}

fn texts(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .expect("a list")
        .iter()
        .map(|item| item.as_str().expect("text"))
        .collect()
}

#[test]
fn bundled_backends_match_their_admission_records() {
    let record: Value =
        serde_json::from_slice(&fs::read(root().join("stdlib/backends.json")).unwrap()).unwrap();
    assert_eq!(record["schema"], "rava.bundled-backends");
    assert_eq!(record["version"], 1);
    let lock: toml::Value =
        toml::from_str(&fs::read_to_string(root().join("Cargo.lock")).unwrap()).unwrap();
    let workspace: toml::Value =
        toml::from_str(&fs::read_to_string(root().join("Cargo.toml")).unwrap()).unwrap();
    let packages = lock["package"].as_array().unwrap();
    let locked = |name: &str, version: &str| {
        packages.iter().find(|package| {
            package["name"].as_str() == Some(name) && package["version"].as_str() == Some(version)
        })
    };
    let backends = record["backends"].as_array().unwrap();
    assert!(!backends.is_empty());
    for backend in backends {
        let name = backend["crate"].as_str().unwrap();
        let version = backend["version"].as_str().unwrap();
        let entry =
            locked(name, version).unwrap_or_else(|| panic!("{name} {version} is not locked"));
        if let Some(source) = backend.get("source").and_then(Value::as_str) {
            // A package kept in the workspace replaces crates.io's: the lock has no registry
            // source or checksum for it, and the record names the published package it began as.
            assert!(
                entry.get("source").is_none() && entry.get("checksum").is_none(),
                "{name}"
            );
            assert_eq!(
                workspace["patch"]["crates-io"][name]["path"].as_str(),
                Some(source),
                "{name}"
            );
            assert!(
                root().join(source).join("PROVENANCE.md").is_file(),
                "{name}"
            );
            assert_eq!(
                backend["origin"]["crate"].as_str(),
                Some(format!("{name} {version}").as_str())
            );
            assert_eq!(
                backend["origin"]["checksum"].as_str().map(str::len),
                Some(64)
            );
            assert!(backend.get("checksum").is_none(), "{name}");
        } else {
            assert_eq!(
                entry["checksum"].as_str(),
                backend["checksum"].as_str(),
                "{name}"
            );
        }
        assert_eq!(
            packages
                .iter()
                .filter(|package| package["name"].as_str() == Some(name))
                .count(),
            1,
            "one locked version of {name}"
        );
        // The depending crate pins exactly this version and these features.
        let dependent = backend["dependent"].as_str().unwrap();
        let manifest: toml::Value = toml::from_str(
            &fs::read_to_string(root().join("crates").join(dependent).join("Cargo.toml")).unwrap(),
        )
        .unwrap();
        let spec = &manifest["dependencies"][name];
        assert_eq!(
            spec["version"].as_str(),
            Some(format!("={version}").as_str())
        );
        assert_eq!(
            spec["default-features"].as_bool(),
            backend["default_features"].as_bool()
        );
        // A dependency without a feature list enables none.
        let features: Vec<&str> = spec
            .get("features")
            .map_or(&[][..], |features| features.as_array().unwrap())
            .iter()
            .map(|feature| feature.as_str().unwrap())
            .collect();
        assert_eq!(features, texts(&backend["features"]), "{name} features");
        // The closure is the lock's transitive dependency list of the crate, no more and no
        // less, so a dependency update that brings a new crate fails here.
        let mut computed = BTreeSet::new();
        let mut pending: Vec<&str> = entry
            .get("dependencies")
            .and_then(toml::Value::as_array)
            .map_or(Vec::new(), |list| {
                list.iter().map(|d| d.as_str().unwrap()).collect()
            });
        while let Some(dependency) = pending.pop() {
            let mut parts = dependency.split(' ');
            let dependency_name = parts.next().unwrap();
            let dependency_version = parts.next();
            let matching: Vec<&toml::Value> = packages
                .iter()
                .filter(|package| {
                    package["name"].as_str() == Some(dependency_name)
                        && dependency_version.is_none_or(|v| package["version"].as_str() == Some(v))
                })
                .collect();
            assert_eq!(matching.len(), 1, "{dependency}");
            let key = (
                dependency_name.to_owned(),
                matching[0]["version"].as_str().unwrap().to_owned(),
            );
            if computed.insert(key) {
                pending.extend(
                    matching[0]
                        .get("dependencies")
                        .and_then(|list| list.as_array())
                        .map_or(Vec::new(), |list| {
                            list.iter().map(|d| d.as_str().unwrap()).collect()
                        }),
                );
            }
        }
        let recorded: BTreeSet<(String, String)> = backend["closure"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["crate"].as_str().unwrap().to_owned(),
                    row["version"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(recorded, computed, "{name} closure");
        // Every crate the backend brings is locked as recorded.
        for row in backend["closure"].as_array().unwrap() {
            let (crate_name, crate_version) = (
                row["crate"].as_str().unwrap(),
                row["version"].as_str().unwrap(),
            );
            let entry = locked(crate_name, crate_version)
                .unwrap_or_else(|| panic!("{crate_name} {crate_version} is not locked"));
            if let Some(source) = row.get("source").and_then(Value::as_str) {
                // The workspace's own copy of a package: patched in, with no checksum.
                assert!(entry.get("checksum").is_none(), "{crate_name}");
                assert_eq!(
                    workspace["patch"]["crates-io"][crate_name]["path"].as_str(),
                    Some(source),
                    "{crate_name}"
                );
            } else {
                assert_eq!(
                    entry["checksum"].as_str(),
                    row["checksum"].as_str(),
                    "{crate_name}"
                );
            }
        }
        // Each piece of evidence names a test function that exists in its file.
        let evidence = texts(&backend["evidence"]);
        assert!(!evidence.is_empty());
        for cited in evidence {
            let (file, path) = cited.split_once("::").unwrap();
            let function = path.rsplit("::").next().unwrap();
            let source = fs::read_to_string(root().join(file))
                .unwrap_or_else(|_| panic!("{name}: {file} is missing"));
            assert!(
                source.contains(&format!("fn {function}(")),
                "{name}: {cited} names no test"
            );
        }
        assert_eq!(backend["target"], "aarch64-apple-darwin", "{name}");
        // An advisory assessment names its advisory, its verdict and why.
        for advisory in backend
            .get("advisories")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
        {
            assert!(
                advisory["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("RUSTSEC-"))
            );
            assert!(matches!(
                advisory["verdict"].as_str(),
                Some("not affected" | "affected")
            ));
            assert!(advisory["reason"].as_str().is_some_and(|r| !r.is_empty()));
        }
        // An admission names its reviewer and has a security renewal at most 90 days on. The
        // product names only ravalang; who reviewed is recorded outside it.
        match backend["state"].as_str().unwrap() {
            "proposed" => {}
            "admitted" => {
                let reviewer = backend["reviewer"].as_str().expect("a reviewer");
                assert!(!reviewer.is_empty());
                let reviewed = days(backend["reviewed_at"].as_str().expect("reviewed_at"));
                let renewal = days(backend["next_review"].as_str().expect("next_review"));
                assert!(
                    (1..=90).contains(&(renewal - reviewed)),
                    "{name}: next_review within 90 days"
                );
            }
            state => panic!("{name}: unknown state {state}"),
        }
    }
}

/// The SQLite record names the bundled engine and the compile options the workspace builds it
/// with.
#[test]
fn the_sqlite_record_names_its_engine_and_compile_options() {
    let record: Value =
        serde_json::from_slice(&fs::read(root().join("stdlib/backends.json")).unwrap()).unwrap();
    let row = record["backends"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["crate"] == "libsqlite3-sys")
        .unwrap();
    let engine = &row["engine"];
    let config = fs::read_to_string(root().join(".cargo/config.toml")).unwrap();
    let flags = config
        .lines()
        .find_map(|line| line.strip_prefix("LIBSQLITE3_FLAGS = "))
        .unwrap()
        .trim_matches('"');
    assert_eq!(engine["compile_options"].as_str(), Some(flags));
    let version = engine["version"].as_str().unwrap();
    let source_id = engine["source_id"].as_str().unwrap();
    assert!(source_id.len() > 64 && version.starts_with("3."));
    // The engine is the amalgamation in the package copy: its source and identity are recorded.
    let source = root().join(row["source"].as_str().unwrap()).join("sqlite3");
    let amalgamation = fs::read(source.join("sqlite3.c")).unwrap();
    let digest: String = sha2::Sha256::digest(&amalgamation)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(engine["source_sha256"].as_str(), Some(digest.as_str()));
    let header = fs::read_to_string(source.join("sqlite3.h")).unwrap();
    assert!(
        header
            .lines()
            .any(|line| line.starts_with("#define SQLITE_SOURCE_ID")
                && line.ends_with(&format!("\"{source_id}\""))),
        "sqlite3.h defines the recorded source identity"
    );
    assert!(
        header.contains(&format!("#define SQLITE_VERSION        \"{version}\"")),
        "sqlite3.h defines the recorded version"
    );
    assert_eq!(
        engine["archive"]["sha3_256"].as_str().map(str::len),
        Some(64)
    );
    assert_eq!(engine["filesystem"], "APFS");
    let manifest = fs::read_to_string(root().join("crates/rava-host/Cargo.toml")).unwrap();
    assert!(
        manifest.contains(&format!("SQLite {version} ")),
        "the host manifest names the bundled SQLite version"
    );
}
