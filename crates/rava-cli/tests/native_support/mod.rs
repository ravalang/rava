//! The configured catalog, selection, Standard payload and host trust root
//! that `rava native` tests run against (Designs 110 and 111).
#![allow(dead_code)]
#[path = "../../../rava-source/test_support/configuration.rs"]
#[allow(dead_code)]
mod configuration_fixture;

use rava_source::{configuration::ObjectKind, native::*, package_identity::Digest};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

pub const XCODE: &str =
    "/Applications/Xcode-beta.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain";
pub const SDK: &str = "/Applications/Xcode-beta.app/Contents/Developer/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk";
pub const PROJECT: &str = "[project]\nname='native-cli'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
pub const OWNER: &str = "ravalang";

/// A real publication of this host for compositions, if one is named.
pub fn host_publication() -> Option<PathBuf> {
    std::env::var_os("RAVA_TEST_HOST_PUBLICATION")
        .map(PathBuf::from)
        .filter(|path| path.join("catalog.json").is_file())
}

/// The adapter SDK closure for this test binary: RAVA_TEST_ADAPTER_SDK, or a
/// fresh closure of the current sources made once by make_sdk.py.
pub fn adapter_sdk() -> PathBuf {
    static SDK: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    SDK.get_or_init(|| {
        if let Some(path) = std::env::var_os("RAVA_TEST_ADAPTER_SDK") {
            return PathBuf::from(path);
        }
        let binary = std::env::current_exe().unwrap();
        let name = binary.file_name().unwrap().to_string_lossy().into_owned();
        let directory =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("adapter-sdk-{name}"));
        if directory.exists() {
            let _ = Command::new("/bin/chmod")
                .args(["-R", "u+w"])
                .arg(&directory)
                .status();
            fs::remove_dir_all(&directory).unwrap();
        }
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let python = std::env::var("PYTHON").unwrap_or_else(|_| "python3".into());
        let output = Command::new(python)
            .arg("-B")
            .arg(workspace.join("tools/native_host/make_sdk.py"))
            .arg("--workspace")
            .arg(&workspace)
            .arg("--output")
            .arg(&directory)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "make_sdk.py failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        directory
    })
    .clone()
}

pub fn available() -> bool {
    Path::new(XCODE).join("usr/bin/clang").is_file() && Path::new(SDK).is_dir()
}
pub fn rust_root() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap())
        .join(".rustup/toolchains/1.96.0-aarch64-apple-darwin")
}

pub fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}
pub fn canonical(value: &Value) -> Vec<u8> {
    rava_source::canonical::encode(value, 16 * 1024 * 1024).unwrap()
}
pub fn tool_file(root: &Path, relative: &str) -> ToolFile {
    let bytes = fs::read(root.join(relative)).unwrap();
    let mode = fs::metadata(root.join(relative))
        .unwrap()
        .permissions()
        .mode();
    ToolFile {
        path: relative.into(),
        length: bytes.len() as u64,
        digest: Digest::parse(&format!("{:x}", Sha256::digest(&bytes))).unwrap(),
        executable: mode & 0o111 != 0,
    }
}
pub fn store<T: serde::Serialize>(trust: &Path, record: &T) -> Digest {
    let (bytes, digest) = encode_with_digest(record, usize::MAX).unwrap();
    write(
        &trust
            .join("inventories")
            .join(format!("{}.json", digest.as_str())),
        &bytes,
    );
    digest
}
pub fn private_directory(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

pub struct Fixture {
    pub root: PathBuf,
    pub selection: PathBuf,
    pub standard: PathBuf,
    pub trust: PathBuf,
}

impl Fixture {
    /// The catalog, selection, Standard payload and trust root; the adapter
    /// SDK closure is `sdk`, or a one-file stand-in when no build reads it.
    pub fn new(sdk: Option<&Path>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-native-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        private_directory(&root);
        let root = fs::canonicalize(root).unwrap();
        let cache = root.join("cache");
        private_directory(&cache);
        // A composition runs this Mac's clang, so its catalog is a real
        // publication of this host (RAVA_TEST_HOST_PUBLICATION, from the macOS
        // qualification) with the compiler identities of this build.
        let host_cc = sdk.and(host_publication());
        let catalog = match &host_cc {
            Some(publication) => configuration_fixture::catalog_from_publication(
                rava_compiler::metadata::digest,
                publication,
            ),
            None => configuration_fixture::catalog(rava_compiler::metadata::digest),
        };
        let catalog_file = root.join("catalog.json");
        fs::write(&catalog_file, catalog.canonical_bytes()).unwrap();
        // A publication's own bindings locate its inventories on this host;
        // rebased artifacts keep the publication's files, under its release
        // root. Without one, inventories bind to empty placeholder roots.
        let published: Vec<(String, String, bool)> = host_cc
            .as_ref()
            .map(|publication| {
                let bindings: Value = serde_json::from_slice(
                    &fs::read(publication.join("local-bindings.json")).unwrap(),
                )
                .unwrap();
                let header: Value =
                    serde_json::from_slice(&fs::read(publication.join("catalog.json")).unwrap())
                        .unwrap();
                bindings["inventories"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| {
                        let digest = row["inventory"].as_str().unwrap().to_string();
                        let artifact = header["objects"].as_array().unwrap().iter().any(|object| {
                            object["digest"] == digest.as_str() && object["kind"] == "artifact"
                        });
                        (digest, row["root"].as_str().unwrap().to_string(), artifact)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut objects = Vec::new();
        let mut inventories = Vec::new();
        for object in &catalog.record().objects {
            let path = root.join(object.digest.as_str());
            fs::write(&path, catalog.object_bytes(&object.digest).unwrap()).unwrap();
            objects.push(json!({"digest": object.digest.as_str(), "file": path}));
            if matches!(
                object.kind,
                ObjectKind::Artifact | ObjectKind::NativeTool | ObjectKind::ToolData
            ) {
                let bound = published
                    .iter()
                    .find(|(digest, _, _)| digest == object.digest.as_str())
                    .or_else(|| {
                        (object.kind == ObjectKind::Artifact)
                            .then(|| published.iter().find(|(_, _, artifact)| *artifact))
                            .flatten()
                    })
                    .map(|(_, root, _)| PathBuf::from(root))
                    .unwrap_or_else(|| root.join(format!("native-{}", object.digest.as_str())));
                inventories.push(json!({"inventory": object.digest.as_str(), "root": bound}));
            }
        }
        let bindings_file = root.join("bindings.json");
        write(
            &bindings_file,
            &canonical(
                &json!({"schema": "rava.local-catalog-bindings", "version": 1,
            "catalog": catalog.digest().as_str(), "objects": objects, "inventories": inventories,
            "reports": [root.join("qualification.json")]}),
            ),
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
        write(
            &selection,
            &canonical(&json!({"schema": "rava.host-selection", "version": 1,
            "catalog": catalog.digest().as_str(), "catalog_file": catalog_file, "bindings_file": bindings_file,
            "input_store": cache, "target": row.target, "profile": "development",
            "approved": [{"target": row.target, "profile": "development", "qualification": row.qualification.as_str()}]})),
        );
        let standard = root.join("standard");
        rava_stdlib::write_payload(&standard).unwrap();
        // The host trust root: the catalog row's cc and this Mac's other tools.
        let trust = root.join("trust");
        private_directory(&trust);
        let cc = row
            .toolchain
            .native_tools
            .iter()
            .find(|tool| tool.key == "cc")
            .unwrap()
            .digest
            .clone();
        write(
            &trust
                .join("inventories")
                .join(format!("{}.json", cc.as_str())),
            catalog.object_bytes(&cc).unwrap(),
        );
        let native = |key: &str, entry: &str| {
            let digest = store(
                &trust,
                &NativeToolInventory {
                    schema: NATIVE_TOOL_SCHEMA.into(),
                    version: 1,
                    key: key.into(),
                    target: rava_stdlib::TARGET.into(),
                    entry: entry.into(),
                    files: vec![tool_file(Path::new(XCODE), entry)],
                    data: vec![],
                },
            );
            HostTool {
                key: key.into(),
                inventory: digest,
                root: XCODE.into(),
            }
        };
        let rust = rust_root();
        let rust_inventory = store(
            &trust,
            &RustToolchainInventory {
                schema: RUST_TOOLCHAIN_SCHEMA.into(),
                version: 1,
                target: rava_stdlib::TARGET.into(),
                release: "1.96.0".into(),
                cargo: "bin/cargo".into(),
                rustc: "bin/rustc".into(),
                files: vec![tool_file(&rust, "bin/cargo"), tool_file(&rust, "bin/rustc")],
            },
        );
        let sysroot = store(
            &trust,
            &ToolDataInventory {
                schema: TOOL_DATA_SCHEMA.into(),
                version: 1,
                target: rava_stdlib::TARGET.into(),
                role: "sysroot".into(),
                files: vec![tool_file(Path::new(SDK), "SDKSettings.json")],
                aliases: json!([]),
                searches: json!([]),
            },
        );
        let sdk_root = match sdk {
            Some(path) => path.to_path_buf(),
            None => {
                let path = root.join("adapter-sdk");
                write(&path.join("README"), b"adapter SDK fixture");
                path
            }
        };
        let mut sdk_files = Vec::new();
        let mut pending = vec![sdk_root.clone()];
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(&directory).unwrap() {
                let entry = entry.unwrap();
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    pending.push(entry.path());
                } else if kind.is_file() && entry.file_name() != ".DS_Store" {
                    let relative = entry
                        .path()
                        .strip_prefix(&sdk_root)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_string();
                    sdk_files.push(tool_file(&sdk_root, &relative));
                }
            }
        }
        sdk_files.sort_by(|a, b| a.path.cmp(&b.path));
        let sdk = store(
            &trust,
            &SdkInventory {
                schema: SDK_INVENTORY_SCHEMA.into(),
                version: 1,
                contract: 1,
                target: rava_stdlib::TARGET.into(),
                files: sdk_files,
            },
        );
        let tools = HostTools {
            schema: HOST_TOOLS_SCHEMA.into(),
            version: 1,
            target: rava_stdlib::TARGET.into(),
            rust_toolchain: HostTool {
                key: "rust".into(),
                inventory: rust_inventory,
                root: rust.to_str().unwrap().into(),
            },
            tools: vec![
                native("ar", "usr/bin/ar"),
                HostTool {
                    key: "cc".into(),
                    inventory: cc,
                    root: if host_cc.is_some() {
                        "/".into()
                    } else {
                        XCODE.into()
                    },
                },
                native("cxx", "usr/bin/clang"),
                native("ranlib", "usr/bin/libtool"),
            ],
            sysroot: HostTool {
                key: "sysroot".into(),
                inventory: sysroot,
                root: SDK.into(),
            },
            sdk: HostTool {
                key: "sdk".into(),
                inventory: sdk,
                root: sdk_root.to_str().unwrap().into(),
            },
        };
        write(
            &trust.join("native-tools.json"),
            &encode_record(&tools, usize::MAX).unwrap(),
        );
        write(
            &trust.join("policy.json"),
            &canonical(&json!({"schema": POLICY_SCHEMA, "version": 1,
            "authority": OWNER, "revision": "1", "trusted_admissions": [], "launch": "frozen-build-snapshot"})),
        );
        Self {
            root,
            selection,
            standard,
            trust,
        }
    }
}
impl Fixture {
    pub fn native(&self, action: &str, extra: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") {
                command.env_remove(key);
            }
        }
        command
            .args(["native", action, "--json", "--manifest"])
            .arg(self.root.join("rava.toml"))
            .arg("--toolchain")
            .arg(&self.selection)
            .arg("--native-policy")
            .arg(self.trust.join("policy.json"))
            .args(extra)
            .env("RAVA_STANDARD_LIBRARY", &self.standard)
            .output()
            .unwrap()
    }
    /// An ordinary command on the fixture package under the host policy:
    /// `rava <command> --manifest ... --toolchain ... --native-policy ...`.
    pub fn ordinary(&self, command: &str, extra: &[&str]) -> Output {
        let mut process = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") {
                process.env_remove(key);
            }
        }
        process
            .arg(command)
            .arg("--manifest")
            .arg(self.root.join("rava.toml"))
            .arg("--toolchain")
            .arg(&self.selection)
            .arg("--native-policy")
            .arg(self.trust.join("policy.json"))
            .args(extra)
            .env("RAVA_STANDARD_LIBRARY", &self.standard)
            .output()
            .unwrap()
    }
    pub fn output_root(&self, name: &str) -> PathBuf {
        let path = self.root.join(name);
        private_directory(&path);
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::env::var_os("RAVA_TEST_KEEP_FIXTURE").is_some() {
            eprintln!("kept fixture {}", self.root.display());
            return;
        }
        let _ = Command::new("/bin/chmod")
            .args(["-R", "u+w"])
            .arg(&self.root)
            .status();
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn json_of(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{error}: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}
