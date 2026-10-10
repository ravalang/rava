#![deny(unsafe_code)]
#![recursion_limit = "256"]
mod build_support;
#[allow(dead_code)]
#[path = "src/payload_fs.rs"]
mod payload_fs;
use build_support::{canonical, digest, fields, relative, value};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::Path,
};

const UNICODE_VERSION: &str = "16.0.0";
const LANGUAGE_PROFILE: &str = "0.1/M06-04-tasks";

fn read(root: &payload_fs::Directory, relative: &str) -> Vec<u8> {
    println!("cargo:rerun-if-changed=../../{relative}");
    let limit = if relative.ends_with(".json") {
        256 * 1024
    } else {
        4 * 1024 * 1024
    };
    root.read(Path::new(relative), limit)
        .unwrap_or_else(|error| panic!("read identity input {relative}: {error}"))
}
fn main() {
    let crate_root = env::var_os("CARGO_MANIFEST_DIR").expect("crate directory");
    let root = Path::new(&crate_root).parent().unwrap().parent().unwrap();
    let directory = payload_fs::Directory::open(root).expect("pin identity input root");
    let root = &directory;
    let output = env::var_os("OUT_DIR").expect("Cargo output directory");
    let output = Path::new(&output);
    let version = env::var("CARGO_PKG_VERSION").expect("package version");
    let target = env::var("TARGET").expect("target triple");
    let compiler_inputs = value(&read(root, "stdlib/compiler-sources.json"));
    fields(&compiler_inputs, &["schema", "compiler", "catalog"]);
    assert_eq!(compiler_inputs["schema"], 1);
    let source_identity = |field: &str| {
        let mut entries = BTreeMap::new();
        for path in compiler_inputs[field]
            .as_array()
            .expect("compiler input paths")
        {
            let path = path.as_str().expect("compiler input path");
            assert!(relative(path), "compiler input must be relative");
            let bytes = read(root, path);
            assert!(
                entries
                    .insert(
                        path,
                        json!({"path":path,"bytes":bytes.len(),"sha256":digest(&bytes)})
                    )
                    .is_none(),
                "duplicate compiler input"
            );
        }
        assert!(!entries.is_empty(), "compiler input inventory is empty");
        canonical(&json!({"schema":1,"sources":entries.into_values().collect::<Vec<_>>() }))
    };
    let compiler_identity = source_identity("compiler");
    let core_catalog_identity = source_identity("catalog");
    let compiler_digest = digest(&compiler_identity);
    let core_catalog_digest = digest(&core_catalog_identity);
    let mut payload = BTreeMap::<String, Vec<u8>>::new();
    payload.insert("identity/compiler-sources.json".into(), compiler_identity);
    payload.insert("identity/core-catalog.json".into(), core_catalog_identity);
    let unicode = read(root, "stdlib/unicode/inputs.json");
    let unicode_value = value(&unicode);
    fields(&unicode_value, &["version", "inputs"]);
    assert_eq!(unicode_value["version"], UNICODE_VERSION);
    let unicode_inputs = unicode_value["inputs"]
        .as_array()
        .expect("Unicode input identities");
    assert!(!unicode_inputs.is_empty());
    let mut unicode_paths = BTreeSet::new();
    for input in unicode_inputs {
        fields(input, &["path", "url", "bytes", "sha256"]);
        build_support::identity_row(input);
        let path = input["path"].as_str().expect("Unicode input path");
        assert!(
            relative(path) && unicode_paths.insert(path.to_ascii_lowercase()),
            "invalid or duplicate Unicode input"
        );
        let bytes = read(root, path);
        assert_eq!(
            bytes.len() as u64,
            input["bytes"].as_u64().unwrap(),
            "Unicode input byte length"
        );
        assert_eq!(
            digest(&bytes),
            input["sha256"].as_str().unwrap(),
            "Unicode input digest"
        );
    }
    assert!(
        unicode_inputs
            .iter()
            .any(|row| row["path"] == "stdlib/unicode/LICENSE.txt"),
        "Unicode license identity required"
    );
    let lock: toml::Value = std::str::from_utf8(&read(root, "Cargo.lock"))
        .unwrap()
        .parse()
        .expect("locked dependencies");
    // Design 75 decision 4: every crate whose code decides a bundled result.
    let manifest = read(root, "stdlib/bridge-dependencies.json");
    let manifest_value = value(&manifest);
    fields(&manifest_value, &["schema", "dependencies", "profiles"]);
    assert_eq!(manifest_value["schema"], 1);
    let profiles = manifest_value["profiles"]
        .as_array()
        .expect("bridge dependency profiles");
    assert_eq!(profiles, &json!([{"module":"Rava.Pattern","profile":"rava-pattern-0.1","unicode":"16.0.0","engines":[{"name":"regex-automata","version":"0.4.18"},{"name":"regex-syntax","version":"0.8.11"}]},{"module":"Rava.Url","profile":"rava-url-0.1","unicode":"16.0.0","engines":[{"name":"url","version":"2.5.8"},{"name":"idna","version":"1.1.0"},{"name":"idna_adapter","version":"1.2.1"},{"name":"icu_normalizer","version":"2.0.1"},{"name":"icu_normalizer_data","version":"2.0.0"},{"name":"icu_properties","version":"2.0.2"},{"name":"icu_properties_data","version":"2.0.1"},{"name":"icu_collections","version":"2.0.0"},{"name":"icu_provider","version":"2.3.1"},{"name":"icu_locale_core","version":"2.3.0"},{"name":"percent-encoding","version":"2.3.2"},{"name":"form_urlencoded","version":"1.2.2"}]},{"module":"Rava.Console","profile":"Unicode17Narrow","unicode":"17.0.0","engines":[{"name":"unicode-width","version":"0.2.2"}]}]).as_array().unwrap().clone());
    let dependencies = manifest_value["dependencies"]
        .as_array()
        .expect("bridge dependency identities");
    assert!(!dependencies.is_empty());
    let mut names = BTreeSet::new();
    for dependency in dependencies {
        fields(dependency, &["name", "version", "url", "bytes", "sha256"]);
        build_support::identity_row(dependency);
        let name = dependency["name"].as_str().expect("dependency name");
        let version = dependency["version"].as_str().expect("dependency version");
        assert!(
            !name.is_empty() && !version.is_empty() && names.insert(name),
            "invalid or duplicate bridge dependency"
        );
        let matching = lock["package"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["name"].as_str() == Some(name) && p["version"].as_str() == Some(version))
            .collect::<Vec<_>>();
        assert_eq!(
            matching.len(),
            1,
            "bridge dependency must have one locked package"
        );
        assert_eq!(
            matching[0]["checksum"].as_str(),
            dependency["sha256"].as_str(),
            "bridge dependency identity differs"
        );
    }
    let unicode_digest = digest(&unicode);
    payload.insert("unicode/inputs.json".into(), unicode);
    payload.insert("bridge-dependencies.json".into(), manifest);
    payload.insert(
        "unicode/LICENSE.txt".into(),
        read(root, "stdlib/unicode/LICENSE.txt"),
    );
    let signatures = read(root, "stdlib/bridge-signatures.json");
    let signatures_value = value(&signatures);
    build_support::signatures(&signatures_value);
    payload.insert("bridge-signatures.json".into(), signatures);
    let sources = value(&read(root, "stdlib/bridge-sources.json"));
    fields(&sources, &["schema", "sources"]);
    assert_eq!(sources["schema"], 1);
    let mut inputs = BTreeMap::new();
    let mut source_paths = BTreeSet::new();
    assert!(
        !sources["sources"]
            .as_array()
            .expect("bridge sources")
            .is_empty()
    );
    for path in sources["sources"].as_array().expect("bridge input sources") {
        let path = path.as_str().expect("source path");
        assert!(relative(path), "bridge input path must be relative");
        assert!(
            source_paths.insert(path.to_ascii_lowercase()),
            "colliding bridge input path"
        );
        let bytes = read(root, path);
        assert!(
            inputs
                .insert(
                    path,
                    json!({"path":path,"bytes":bytes.len(),"sha256":digest(&bytes)})
                )
                .is_none(),
            "duplicate bridge input"
        );
    }
    let mut dependencies = dependencies.clone();
    dependencies.sort_by(|a, b| {
        (a["name"].as_str(), a["version"].as_str())
            .cmp(&(b["name"].as_str(), b["version"].as_str()))
    });
    let bridge = canonical(&json!({
        "bridge_schema":2,
        "signature_table":signatures_value,
        "unicode_data_manifest_digest":unicode_digest,
        "dependencies":dependencies,
        "profiles":profiles,
        "sources":inputs.into_values().collect::<Vec<_>>()
    }));
    let bridge_digest = digest(&bridge);
    let bridge_symbol = format!("rava_standard_bridge_{bridge_digest}");
    payload.insert("bridge.json".into(), bridge);

    let module_inputs = value(&read(root, "stdlib/modules.json"));
    fields(&module_inputs, &["schema", "modules"]);
    assert_eq!(module_inputs["schema"], 1);
    let mut modules = BTreeMap::new();
    let mut paths = std::collections::BTreeSet::new();
    let mut domains = std::collections::BTreeSet::new();
    let mut total = 0usize;
    for module in module_inputs["modules"]
        .as_array()
        .expect("standard modules")
    {
        fields(module, &["domain", "path", "dependencies"]);
        let domain = module["domain"].as_str().expect("module domain");
        assert!(
            domain.starts_with("Rava.")
                && domain.split('.').all(|part| {
                    part.starts_with(|c: char| c.is_ascii_uppercase())
                        && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                }),
            "invalid standard domain"
        );
        assert!(
            domains.insert(domain.to_ascii_lowercase()),
            "colliding standard domains"
        );
        let path = module["path"].as_str().expect("module path");
        assert!(relative(path) && path.ends_with(".rava"));
        assert!(
            paths.insert(path.to_ascii_lowercase()),
            "duplicate module path"
        );
        let bytes = read(root, &format!("stdlib/{path}"));
        total = total.checked_add(bytes.len()).expect("library source size");
        assert!(
            total <= 4 * 1024 * 1024,
            "standard source total exceeds size limit"
        );
        let mut dependencies = module["dependencies"]
            .as_array()
            .expect("standard dependencies")
            .iter()
            .map(|domain| domain.as_str().expect("dependency domain").to_owned())
            .collect::<Vec<_>>();
        dependencies.sort();
        assert!(!dependencies.windows(2).any(|pair| pair[0] == pair[1]));
        assert!(
            modules
                .insert(
                    domain,
                    json!({"domain":domain,"path":path,"bytes":bytes.len(),"sha256":digest(&bytes),"dependencies":dependencies})
                )
                .is_none(),
            "duplicate standard module"
        );
        assert!(payload.insert(path.into(), bytes).is_none());
    }
    assert!(!modules.is_empty() && modules.len() <= 64);
    assert!(
        modules.values().all(|module| module["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .all(|dependency| modules.contains_key(dependency.as_str().unwrap()))),
        "unknown standard dependency"
    );
    assert!(total <= 4 * 1024 * 1024);
    let catalog = canonical(&json!({
        "catalog_schema":1,
        "toolchain_version":version,
        "language_profile":LANGUAGE_PROFILE,
        "unicode_profile":UNICODE_VERSION,
        "unicode_data_manifest_digest":unicode_digest,
        "bridge_digest":bridge_digest,
        "modules":modules.into_values().collect::<Vec<_>>()
    }));
    assert!(catalog.len() <= 256 * 1024);
    let bundle_digest = digest(&catalog);
    payload.insert("catalog.json".into(), catalog);

    let information = canonical(&json!({
        "catalog_schema":1,
        "toolchain_version":version,
        "language_profile":LANGUAGE_PROFILE,
        "unicode_version":UNICODE_VERSION,
        "bundle_digest":bundle_digest,
        "bridge_digest":bridge_digest,
        "bridge_symbol":bridge_symbol,
        "payload":payload.iter().map(|(path, bytes)| json!({"path":path,"bytes":bytes.len(),"sha256":digest(bytes)})).collect::<Vec<_>>()
    }));
    let mut generated = format!(
        "pub const TARGET: &str = {target:?};\npub const COMPILER_DIGEST: &str = {compiler_digest:?};\npub const CORE_CATALOG_DIGEST: &str = {core_catalog_digest:?};\npub const CATALOG_SCHEMA: u64 = 1;\npub const TOOLCHAIN_VERSION: &str = {version:?};\npub const LANGUAGE_PROFILE: &str = {LANGUAGE_PROFILE:?};\npub const UNICODE_VERSION: &str = {UNICODE_VERSION:?};\npub const BUNDLE_DIGEST: &str = {bundle_digest:?};\npub const BRIDGE_DIGEST: &str = {bridge_digest:?};\npub const BRIDGE_SYMBOL: &str = {bridge_symbol:?};\npub const CATALOG_BYTES: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/payload/catalog.json\"));\npub const BRIDGE_BYTES: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/payload/bridge.json\"));\npub const COMPILER_IDENTITY_BYTES: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/payload/identity/compiler-sources.json\"));\npub const CORE_CATALOG_IDENTITY_BYTES: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/payload/identity/core-catalog.json\"));\npub const IDENTITY_JSON: &str = include_str!(concat!(env!(\"OUT_DIR\"), \"/identity.json\"));\npub const PAYLOAD_FILES: &[PayloadFile] = &[\n"
    );
    for (path, bytes) in payload {
        let destination = output.join("payload").join(&path);
        fs::create_dir_all(destination.parent().unwrap()).expect("payload directory");
        fs::write(&destination, bytes).expect("generated payload");
        generated.push_str(&format!(
            "PayloadFile {{ path: {path:?}, bytes: include_bytes!(concat!(env!(\"OUT_DIR\"), \"/payload/{path}\")) }},\n"
        ));
    }
    generated.push_str("] ;\n");
    generated.push_str(&format!(
        "#[macro_export]\nmacro_rules! export_bridge_identity {{ () => {{ #[allow(unsafe_code)] #[unsafe(export_name = {bridge_symbol:?})] pub extern \"C\" fn rava_standard_bridge_identity() {{}} }}; }}\n"
    ));
    fs::write(output.join("identity.json"), information).expect("identity description");
    fs::write(output.join("identity.rs"), generated).expect("generated constants");
}
