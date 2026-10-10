//! Bundled backends match their admission records (Design 112, decision 5 and
//! implementation notes): a changed version, checksum, feature set or locked
//! closure fails until stdlib/backends.json is renewed.
use serde_json::Value;
use std::{fs, path::Path};

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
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
        assert_eq!(
            entry["checksum"].as_str(),
            backend["checksum"].as_str(),
            "{name}"
        );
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
        // Every crate the backend brings is locked as recorded.
        for row in backend["closure"].as_array().unwrap() {
            let (crate_name, crate_version) = (
                row["crate"].as_str().unwrap(),
                row["version"].as_str().unwrap(),
            );
            let entry = locked(crate_name, crate_version)
                .unwrap_or_else(|| panic!("{crate_name} {crate_version} is not locked"));
            assert_eq!(
                entry["checksum"].as_str(),
                row["checksum"].as_str(),
                "{crate_name}"
            );
        }
        assert!(!texts(&backend["evidence"]).is_empty());
        match backend["state"].as_str().unwrap() {
            "proposed" => {}
            "admitted" => assert!(backend["reviewer"].is_string()),
            state => panic!("{name}: unknown state {state}"),
        }
    }
}
