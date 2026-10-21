//! Native builds against the real host tools of this Mac. Each test builds its
//! own trust root, inventories and package in a private temporary directory.
use super::{
    identity::OutputRoot,
    run::{BuildRequest, run_build},
    staging::{InputSources, cargo_configuration_text, remove_tree},
    supervisor::{self, Remaining, StepCommand},
    trust_root::TrustRoot,
};
use rava_source::{
    native::*,
    package_identity::{Digest, ModuleId, ModuleOwner},
};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{Duration, Instant},
};

const XCODE: &str =
    "/Applications/Xcode-beta.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain";
const SDK: &str = "/Applications/Xcode-beta.app/Contents/Developer/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk";
const TARGET: &str = "aarch64-apple-darwin";
const OWNER: &str = "ravalang";

fn rust_root() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap())
        .join(".rustup/toolchains/1.96.0-aarch64-apple-darwin")
}
fn available() -> bool {
    Path::new(XCODE).join("usr/bin/clang").is_file()
        && Path::new(SDK).is_dir()
        && rust_root().join("bin/cargo").is_file()
}

struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rava-native-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        Self(std::fs::canonicalize(path).unwrap())
    }
    fn child(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        path
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        remove_tree(&self.0);
    }
}

fn tool_file(root: &Path, relative: &str) -> ToolFile {
    let path = root.join(relative);
    let bytes = std::fs::read(&path).unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    ToolFile {
        path: relative.into(),
        length: bytes.len() as u64,
        digest: Digest::parse(&format!("{:x}", Sha256::digest(&bytes))).unwrap(),
        executable: mode & 0o111 != 0,
    }
}
fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}
fn store<T: serde::Serialize>(root: &Path, record: &T) -> Digest {
    let (bytes, digest) = encode_with_digest(record, usize::MAX).unwrap();
    write(
        &root
            .join("inventories")
            .join(format!("{}.json", digest.as_str())),
        &bytes,
    );
    digest
}

/// A trust root template with this host's tool inventories, verified once per
/// test process so each test copies records instead of rehashing the tools.
fn template() -> &'static Path {
    static TEMPLATE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    TEMPLATE.get_or_init(|| {
        let root =
            std::env::temp_dir().join(format!("rava-native-template-{}", std::process::id()));
        if root.exists() {
            remove_tree(&root);
        }
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let native = |key: &str, entry: &str, extra: &[&str]| {
            let mut files: Vec<ToolFile> = std::iter::once(entry)
                .chain(extra.iter().copied())
                .map(|f| tool_file(Path::new(XCODE), f))
                .collect();
            files.sort();
            let digest = store(
                &root,
                &NativeToolInventory {
                    schema: NATIVE_TOOL_SCHEMA.into(),
                    version: 1,
                    key: key.into(),
                    target: TARGET.into(),
                    entry: entry.into(),
                    files,
                    data: vec![],
                },
            );
            HostTool {
                key: key.into(),
                inventory: digest,
                root: XCODE.into(),
            }
        };
        let tools = vec![
            native("ar", "usr/bin/ar", &[]),
            native("cc", "usr/bin/clang", &[]),
            native("cxx", "usr/bin/clang", &[]),
            native("ranlib", "usr/bin/libtool", &["usr/lib/libLTO.dylib"]),
        ];
        let rust = rust_root();
        let rust_digest = store(
            &root,
            &RustToolchainInventory {
                schema: RUST_TOOLCHAIN_SCHEMA.into(),
                version: 1,
                target: TARGET.into(),
                release: "1.96.0".into(),
                cargo: "bin/cargo".into(),
                rustc: "bin/rustc".into(),
                files: vec![tool_file(&rust, "bin/cargo"), tool_file(&rust, "bin/rustc")],
            },
        );
        let sysroot_digest = store(
            &root,
            &ToolDataInventory {
                schema: TOOL_DATA_SCHEMA.into(),
                version: 1,
                target: TARGET.into(),
                role: "sysroot".into(),
                files: vec![tool_file(Path::new(SDK), "SDKSettings.json")],
                aliases: json!([]),
                searches: json!([]),
            },
        );
        // A one-file adapter SDK closure: builds never read it, and
        // compositions verify their own.
        let sdk_root = root.join("adapter-sdk");
        write(&sdk_root.join("README"), b"adapter SDK fixture");
        let sdk_digest = store(
            &root,
            &SdkInventory {
                schema: SDK_INVENTORY_SCHEMA.into(),
                version: 1,
                contract: 1,
                target: TARGET.into(),
                files: vec![tool_file(&sdk_root, "README")],
            },
        );
        let host = HostTools {
            schema: HOST_TOOLS_SCHEMA.into(),
            version: 1,
            target: TARGET.into(),
            rust_toolchain: HostTool {
                key: "rust".into(),
                inventory: rust_digest,
                root: rust.to_str().unwrap().into(),
            },
            tools,
            sysroot: HostTool {
                key: "sysroot".into(),
                inventory: sysroot_digest,
                root: SDK.into(),
            },
            sdk: HostTool {
                key: "sdk".into(),
                inventory: sdk_digest,
                root: sdk_root.to_str().unwrap().into(),
            },
        };
        write(
            &root.join("native-tools.json"),
            &encode_record(&host, usize::MAX).unwrap(),
        );
        write_policy(&root);
        // Verify every tool once, which records their verified identities.
        let trust = TrustRoot::open(&root.join("policy.json")).unwrap();
        super::tools::verify(&trust, &trust.host_tools().unwrap().plan_tools()).unwrap();
        root
    })
}

fn write_policy(root: &Path) {
    let policy = Policy {
        schema: POLICY_SCHEMA.into(),
        version: 1,
        authority: OWNER.into(),
        revision: "1".into(),
        trusted_admissions: vec![],
        launch: "frozen-build-snapshot".into(),
    };
    write(
        &root.join("policy.json"),
        &encode_record(&policy, usize::MAX).unwrap(),
    );
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o700)).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
}

/// A trust root with this host's tools. `ar_override` replaces ar's recorded
/// digest, to model a substituted tool.
fn trust_root(scratch: &Scratch, ar_override: Option<Digest>) -> PathBuf {
    let root = scratch.0.join("trust");
    copy_tree(template(), &root);
    write_policy(&root);
    if let Some(digest) = ar_override {
        let mut host = HostTools::read(&std::fs::read(root.join("native-tools.json")).unwrap())
            .unwrap()
            .0;
        let mut file = tool_file(Path::new(XCODE), "usr/bin/ar");
        file.digest = digest;
        host.tools[0].inventory = store(
            &root,
            &NativeToolInventory {
                schema: NATIVE_TOOL_SCHEMA.into(),
                version: 1,
                key: "ar".into(),
                target: TARGET.into(),
                entry: "usr/bin/ar".into(),
                files: vec![file],
                data: vec![],
            },
        );
        write(
            &root.join("native-tools.json"),
            &encode_record(&host, usize::MAX).unwrap(),
        );
    }
    root
}

fn now() -> Timestamp {
    Timestamp::from_seconds(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
}

fn limits() -> serde_json::Value {
    json!({"steps": 8, "processes": 64, "concurrent_processes": 6, "cpu_seconds": 300,
           "elapsed_seconds": 300, "memory_bytes": 4u64 << 30, "staging_bytes": 1u64 << 30,
           "log_bytes": 1u64 << 20, "output_bytes": 1u64 << 27})
}

fn archive_recipe() -> Recipe {
    let value = json!({"schema": RECIPE_SCHEMA, "version": 1, "key": "add", "target": TARGET,
        "engines": ["native", "reference"],
        "steps": [
            {"key": "compile", "after": [], "tool": "cc", "cwd": ".", "environment": [], "cargo": null,
             "inputs": [{"own": "native/add.c"}], "outputs": ["add.o"],
             "arguments": [{"literal": "-c"}, {"literal": "-O2"}, {"input": {"own": "native/add.c"}},
                           {"literal": "-o"}, {"output": "add.o"}]},
            {"key": "archive", "after": ["compile"], "tool": "ar", "cwd": ".", "environment": [], "cargo": null,
             "inputs": [{"step": "compile", "path": "add.o"}], "outputs": ["lib/libadd.a"],
             "arguments": [{"literal": "rcs"}, {"output": "lib/libadd.a"}, {"input": {"step": "compile", "path": "add.o"}}]}],
        "outputs": [{"path": "lib/libadd.a", "kind": "static-archive", "max_bytes": 1 << 20}],
        "limits": limits()});
    Recipe::read(&rava_source::canonical::encode(&value, usize::MAX).unwrap())
        .unwrap()
        .0
}

struct Fixture {
    scratch: Scratch,
    trust: PathBuf,
    package: PathBuf,
    output: PathBuf,
    plan: ExecutablePlan,
    plan_digest: Digest,
    recipe: Recipe,
}

fn fixture(
    name: &str,
    ar_override: Option<Digest>,
    recipe: Recipe,
    files: &[(&str, &[u8])],
) -> Fixture {
    let scratch = Scratch::new(name);
    let trust = trust_root(&scratch, ar_override);
    let package = scratch.child("package");
    let mut own = BTreeMap::new();
    for (path, bytes) in files {
        write(&package.join(path), bytes);
        own.insert(
            path.to_string(),
            FileIdentity {
                length: bytes.len() as u64,
                digest: digest_bytes(bytes),
            },
        );
    }
    let output = scratch.child("output");
    let tools = TrustRoot::open(&trust.join("policy.json"))
        .unwrap()
        .host_tools()
        .unwrap()
        .plan_tools();
    let recipe_digest = encode_with_digest(&recipe, usize::MAX).unwrap().1;
    let plan = expand(&PlanInputs {
        recipe: &recipe,
        recipe_digest: &recipe_digest,
        configuration_digest: &digest_bytes(b"configuration"),
        target: TARGET,
        owner: &ModuleId {
            owner: ModuleOwner::Local {
                instance: digest_bytes(b"instance"),
            },
            domain: "Adder".into(),
        },
        own: &own,
        dependencies: &BTreeMap::new(),
        tools: &tools,
        generated_bindings: &[],
    })
    .unwrap();
    let plan_digest = plan.encode().unwrap().1;
    Fixture {
        scratch,
        trust,
        package,
        output,
        plan,
        plan_digest,
        recipe,
    }
}

fn build(fixture: &Fixture) -> Result<super::BuildResult, NativeError> {
    build_with(fixture, BuildInputsKind::Qualification)
}

fn build_with(
    fixture: &Fixture,
    inputs: BuildInputsKind,
) -> Result<super::BuildResult, NativeError> {
    let trust = TrustRoot::open(&fixture.trust.join("policy.json")).unwrap();
    let root = OutputRoot::open(&fixture.output).unwrap();
    let cancel = AtomicBool::new(false);
    run_build(&BuildRequest {
        trust: &trust,
        plan: &fixture.plan,
        plan_digest: &fixture.plan_digest,
        mode: Mode::Qualification,
        output_root: &root,
        sources: &InputSources {
            own: fixture.package.clone(),
            dependencies: BTreeMap::new(),
            trees: BTreeMap::new(),
        },
        target: TARGET,
        release: true,
        outputs: &fixture.recipe.outputs,
        prerequisites: &BTreeSet::new(),
        inputs: BuildInputs {
            kind: inputs,
            digest: digest_bytes(b"inputs"),
        },
        now: now(),
        cancel: &cancel,
    })
}

const ADD_C: &[u8] = b"int rava_add(int a, int b) { return a + b; }\n";

fn entries(path: &Path) -> usize {
    std::fs::read_dir(path).unwrap().count()
}

#[test]
fn a_qualification_build_of_a_c_archive_publishes_validated_outputs() {
    if !available() {
        return;
    }
    let fixture = fixture(
        "archive",
        None,
        archive_recipe(),
        &[("native/add.c", ADD_C)],
    );
    let result = build(&fixture).unwrap();
    assert_eq!(
        result
            .steps
            .iter()
            .map(|s| s.key.as_str())
            .collect::<Vec<_>>(),
        ["compile", "archive"]
    );
    assert_eq!(result.record.mode, Mode::Qualification);
    assert_eq!(result.record.inputs.kind, BuildInputsKind::Qualification);
    assert_eq!(result.record.outputs.len(), 1);
    let archive = std::fs::read(result.run_directory.join("outputs/lib/libadd.a")).unwrap();
    assert!(super::outputs::arm64_archive(&archive));
    assert_eq!(result.record.outputs[0].digest, digest_bytes(&archive));
    let record = std::fs::read(result.run_directory.join("build-record.json")).unwrap();
    assert_eq!(BuildRecord::read(&record).unwrap().1, result.record_digest);
    assert!(result.run_directory.join("logs/compile.stderr").is_file());
    assert!(
        !result.run_directory.join("work").exists(),
        "scratch work is removed"
    );
    // Staged inputs are read-only copies.
    let staged = result.run_directory.join("inputs/own/native/add.c");
    assert_eq!(std::fs::read(&staged).unwrap(), ADD_C);
    assert_eq!(
        std::fs::metadata(&staged).unwrap().permissions().mode() & 0o777,
        0o444
    );
}

/// Design 61 N04: the trust root is opened under its pinned directory only,
/// and each record must be a regular, privately owned, canonical and
/// correctly named file within its size limit.
#[test]
fn trust_roots_refuse_links_shared_writes_and_malformed_or_misnamed_records() {
    if !available() {
        return;
    }
    let scratch = Scratch::new("trust-files");
    let root = trust_root(&scratch, None);
    let policy = root.join("policy.json");
    let open = || match TrustRoot::open(&policy) {
        Ok(_) => String::new(),
        Err(error) => error.detail,
    };
    assert_eq!(open(), "");
    let refused = |error: String, expected: &str| {
        assert!(error.contains(expected), "expected {expected:?}: {error}");
    };
    refused(
        TrustRoot::open(&root.join("native-tools.json"))
            .err()
            .unwrap()
            .detail,
        "policy.json",
    );
    let original = std::fs::read(&policy).unwrap();
    let mode = |path: &Path, bits: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits)).unwrap()
    };
    // Writable by others: the root and any record.
    mode(&policy, 0o666);
    refused(open(), "writable by group or others");
    mode(&policy, 0o600);
    mode(&root, 0o777);
    refused(open(), "writable by group or others");
    mode(&root, 0o700);
    // A link or another kind of file in place of a record.
    let elsewhere = scratch.0.join("elsewhere.json");
    std::fs::write(&elsewhere, &original).unwrap();
    std::fs::remove_file(&policy).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &policy).unwrap();
    refused(open(), "cannot open policy.json");
    std::fs::remove_file(&policy).unwrap();
    std::fs::create_dir(&policy).unwrap();
    refused(open(), "cannot open policy.json");
    std::fs::remove_dir(&policy).unwrap();
    // Unknown fields, duplicate keys and oversize records.
    let text = String::from_utf8(original.clone()).unwrap();
    for (bytes, expected) in [
        (text.replacen('{', "{\"extra\":1,", 1).into_bytes(), ""),
        (
            text.replacen("{\"authority\"", "{\"authority\":\"x\",\"authority\"", 1)
                .into_bytes(),
            "",
        ),
        (vec![b' '; MAX_TRUST_RECORD_BYTES + 1], "exceeds"),
    ] {
        write(&policy, &bytes);
        let error = open();
        assert!(
            !error.is_empty(),
            "accepted {}",
            String::from_utf8_lossy(&bytes[..40])
        );
        refused(error, expected);
    }
    write(&policy, &original);
    assert_eq!(open(), "");
    // Addressed records are named by their digest.
    let trust = TrustRoot::open(&policy).unwrap();
    let named = digest_bytes(b"the expected bytes");
    let admissions = root.join("admissions");
    std::fs::create_dir_all(&admissions).unwrap();
    mode(&admissions, 0o700);
    write(
        &admissions.join(format!("{}.json", named.as_str())),
        b"other bytes",
    );
    refused(
        trust
            .addressed("admissions", &named, MAX_TRUST_RECORD_BYTES)
            .unwrap_err()
            .detail,
        "does not hash to its name",
    );
}

/// Design 61 N25: a qualification build serves its qualification inputs
/// only; a lock's inputs, which admitted builds take, are refused before
/// anything is staged.
#[test]
fn a_qualification_build_refuses_a_locks_inputs_before_staging() {
    if !available() {
        return;
    }
    let fixture = fixture(
        "locked-inputs",
        None,
        archive_recipe(),
        &[("native/add.c", ADD_C)],
    );
    let error = build_with(&fixture, BuildInputsKind::Locked).unwrap_err();
    assert_eq!(error.reason, NativeReason::NotAuthorized);
    assert!(
        error.detail.contains("qualification inputs"),
        "{}",
        error.detail
    );
    assert_eq!(entries(&fixture.output), 0, "nothing was staged");
}

#[test]
fn archives_whose_objects_run_code_before_main_are_recognised() {
    if !available() {
        return;
    }
    // Design 61 N16: a constructor runs before the program's entry.
    let archive = |name: &str, source: &[u8]| {
        let fixture = fixture(name, None, archive_recipe(), &[("native/add.c", source)]);
        let result = build(&fixture).unwrap();
        std::fs::read(result.run_directory.join("outputs/lib/libadd.a")).unwrap()
    };
    let plain = archive("plain", ADD_C);
    assert!(super::outputs::initializer_members(&plain).is_empty());
    let constructed = archive(
        "constructor",
        b"int rava_started;\nstatic void early(void) __attribute__((constructor));\nstatic void early(void) { rava_started = 1; }\nint rava_add(int a, int b) { return a + b; }\n",
    );
    assert!(super::outputs::arm64_archive(&constructed));
    assert_eq!(super::outputs::initializer_members(&constructed), ["add.o"]);
    assert_eq!(
        super::outputs::initializer_members(b"!<arch>\nshort"),
        ["(the archive is malformed)"]
    );
}

#[test]
fn a_substituted_tool_or_too_little_disk_refuses_before_staging() {
    if !available() {
        return;
    }
    let fixture = fixture(
        "substituted",
        Some(digest_bytes(b"another ar")),
        archive_recipe(),
        &[("native/add.c", ADD_C)],
    );
    let error = build(&fixture).unwrap_err();
    assert_eq!(error.reason, NativeReason::Integrity, "{error}");
    assert_eq!(entries(&fixture.output), 0);
    // A plan whose staging allowance exceeds the free space.
    let mut disk = self::fixture("disk", None, archive_recipe(), &[("native/add.c", ADD_C)]);
    disk.plan.limits.staging_bytes = u64::MAX;
    disk.plan_digest = disk.plan.encode().unwrap().1;
    assert_eq!(build(&disk).unwrap_err().reason, NativeReason::BuildLimit);
    assert_eq!(entries(&disk.output), 0);
}

#[test]
fn an_input_changed_after_planning_is_refused_and_outputs_are_discarded() {
    if !available() {
        return;
    }
    let fixture = fixture(
        "changed",
        None,
        archive_recipe(),
        &[("native/add.c", ADD_C)],
    );
    write(
        &fixture.package.join("native/add.c"),
        b"int rava_add(int a, int b) { return a - b; }\n",
    );
    let error = build(&fixture).unwrap_err();
    assert_eq!(error.reason, NativeReason::Integrity);
    let run = std::fs::read_dir(&fixture.output)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(!run.join("work").exists() && !run.join("outputs").exists());
}

#[test]
fn a_failing_compile_reports_the_step_and_publishes_nothing() {
    if !available() {
        return;
    }
    let fixture = fixture(
        "failing",
        None,
        archive_recipe(),
        &[("native/add.c", b"this is not C\n")],
    );
    let error = build(&fixture).unwrap_err();
    assert_eq!(error.reason, NativeReason::BuildFailed);
    assert!(error.detail.contains("step compile exited"), "{error}");
    let _ = &fixture.scratch;
}

fn cargo_recipe() -> Recipe {
    let value = json!({"schema": RECIPE_SCHEMA, "version": 1, "key": "adder", "target": TARGET,
        "engines": ["native", "reference"],
        "steps": [{"key": "build", "after": [], "tool": "cargo", "cwd": ".", "environment": [], "arguments": [],
            "inputs": [{"own": "native/Cargo.lock"}, {"own": "native/Cargo.toml"}, {"own": "native/src/lib.rs"},
                       {"own": "native/vendor/index.json"}],
            "outputs": ["target/aarch64-apple-darwin/release/libadder.a"],
            "cargo": {"manifest": {"own": "native/Cargo.toml"}, "lock": {"own": "native/Cargo.lock"},
                      "vendor_index": {"own": "native/vendor/index.json"}, "packages": [], "features": [],
                      "default_features": true, "selected_packages": []}}],
        "outputs": [{"path": "target/aarch64-apple-darwin/release/libadder.a", "kind": "static-archive", "max_bytes": 1 << 26}],
        "limits": limits()});
    Recipe::read(&rava_source::canonical::encode(&value, usize::MAX).unwrap())
        .unwrap()
        .0
}

#[test]
fn a_cargo_static_library_builds_offline_with_the_host_owned_invocation() {
    if !available() {
        return;
    }
    let manifest = b"[package]\nname = \"adder\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\ncrate-type = [\"staticlib\"]\n\n[workspace]\n";
    let lock = b"# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = \"adder\"\nversion = \"0.1.0\"\n";
    let library =
        b"#[unsafe(no_mangle)]\npub extern \"C\" fn rava_add(a: i32, b: i32) -> i32 { a + b }\n";
    let index = encode_record(
        &VendorIndex {
            schema: VENDOR_INDEX_SCHEMA.into(),
            version: 1,
            packages: vec![],
        },
        usize::MAX,
    )
    .unwrap();
    let built = fixture(
        "cargo",
        None,
        cargo_recipe(),
        &[
            ("native/Cargo.toml", manifest),
            ("native/Cargo.lock", lock),
            ("native/src/lib.rs", library),
            ("native/vendor/index.json", &index),
        ],
    );
    let result = build(&built).unwrap();
    assert_eq!(
        result
            .steps
            .iter()
            .map(|s| s.key.as_str())
            .collect::<Vec<_>>(),
        ["build.metadata", "build"]
    );
    let archive = std::fs::read(
        result
            .run_directory
            .join("outputs/target/aarch64-apple-darwin/release/libadder.a"),
    )
    .unwrap();
    assert!(super::outputs::arm64_archive(&archive));
    // A declared package that Cargo does not select is a closure mismatch.
    let mut recipe = cargo_recipe();
    recipe.steps[0]
        .cargo
        .as_mut()
        .unwrap()
        .selected_packages
        .push(SelectedPackage {
            name: "zeroize".into(),
            version: "1.9.0".into(),
            source_digest: digest_bytes(b"zeroize"),
            role: PackageRole::Target,
            features: vec![],
        });
    let mismatch = fixture(
        "closure",
        None,
        recipe,
        &[
            ("native/Cargo.toml", manifest),
            ("native/Cargo.lock", lock),
            ("native/src/lib.rs", library),
            ("native/vendor/index.json", &index),
        ],
    );
    let error = build(&mismatch).unwrap_err();
    assert!(error.detail.contains("Cargo closure differs"), "{error}");
}

fn shell(key: &str, script: &str, scratch: &Path) -> StepCommand {
    StepCommand {
        key: key.into(),
        program: "/bin/sh".into(),
        arguments: vec!["-c".into(), script.into()],
        cwd: scratch.to_path_buf(),
        environment: vec![("PATH".into(), "/bin:/usr/bin".into())],
        stdout: scratch.join(format!("{key}.stdout")),
        stderr: scratch.join(format!("{key}.stderr")),
    }
}
fn remaining(seconds: u64) -> Remaining {
    Remaining {
        processes: 64,
        concurrent: 8,
        cpu_seconds: 60.0,
        deadline: Instant::now() + Duration::from_secs(seconds),
        memory_bytes: 4 << 30,
        staging_bytes: 1 << 30,
        log_bytes: 1 << 20,
    }
}
fn group_is_empty(after: Instant) -> bool {
    // Every child of the supervisor was reaped: no sleep of this test survives.
    let output = std::process::Command::new("/bin/ps")
        .args(["-axo", "command"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    let _ = after;
    !text.lines().any(|line| line.contains("sleep 4242"))
}

#[test]
fn limits_stop_steps_and_settle_every_child() {
    let scratch = Scratch::new("limits");
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    // CPU.
    let mut budget = remaining(60);
    budget.cpu_seconds = 1.0;
    let error = supervisor::run(
        &shell("spin", "while :; do :; done", &scratch.0),
        &mut budget,
        &scratch.0,
        &cancel,
    )
    .unwrap_err();
    assert_eq!(error.reason, NativeReason::BuildLimit, "{error}");
    // Wall time, with a child that ignores TERM.
    let error = supervisor::run(
        &shell("slow", "trap '' TERM; sleep 4242 & wait", &scratch.0),
        &mut remaining(1),
        &scratch.0,
        &cancel,
    )
    .unwrap_err();
    assert!(error.detail.contains("elapsed_seconds"), "{error}");
    // Logs.
    let mut budget = remaining(60);
    budget.log_bytes = 1000;
    let error = supervisor::run(
        &shell(
            "chatty",
            "while :; do echo xxxxxxxxxxxxxxxxxxxxxxxx; done",
            &scratch.0,
        ),
        &mut budget,
        &scratch.0,
        &cancel,
    )
    .unwrap_err();
    assert!(error.detail.contains("log_bytes"), "{error}");
    // Concurrent processes.
    let mut budget = remaining(60);
    budget.concurrent = 2;
    let error = supervisor::run(
        &shell("fan", "sleep 1 & sleep 1 & sleep 1 & wait", &scratch.0),
        &mut budget,
        &scratch.0,
        &cancel,
    )
    .unwrap_err();
    assert!(error.detail.contains("concurrent_processes"), "{error}");
    // Memory, observed from the group's resident size.
    let mut budget = remaining(60);
    budget.memory_bytes = 1;
    let error = supervisor::run(
        &shell("memory", "sleep 1", &scratch.0),
        &mut budget,
        &scratch.0,
        &cancel,
    )
    .unwrap_err();
    assert!(error.detail.contains("memory_bytes"), "{error}");
    assert!(group_is_empty(started));
}

#[test]
fn an_escaped_child_fails_the_step_and_is_killed() {
    let scratch = Scratch::new("escape");
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let error = supervisor::run(
        &shell("escape", "sleep 4242 & exit 0", &scratch.0),
        &mut remaining(60),
        &scratch.0,
        &cancel,
    )
    .unwrap_err();
    assert!(error.detail.contains("escaped"), "{error}");
    assert!(group_is_empty(started));
    // A clean step reports its exit and uses its share of the limits.
    let mut budget = remaining(60);
    let report = supervisor::run(
        &shell("clean", "echo done", &scratch.0),
        &mut budget,
        &scratch.0,
        &cancel,
    )
    .unwrap();
    assert!(report.succeeded());
    assert!(budget.processes < 64);
    let failed = supervisor::run(
        &shell("fails", "exit 3", &scratch.0),
        &mut remaining(60),
        &scratch.0,
        &cancel,
    )
    .unwrap();
    assert_eq!(failed.exit_code, Some(3));
}

#[test]
fn steps_see_only_their_declared_environment() {
    let scratch = Scratch::new("environment");
    let cancel = AtomicBool::new(false);
    // SAFETY of the test: the variable is set in this process only.
    let mut command = shell("environment", "env", &scratch.0);
    command.environment.push(("DECLARED".into(), "yes".into()));
    supervisor::run(&command, &mut remaining(60), &scratch.0, &cancel).unwrap();
    let seen = std::fs::read_to_string(scratch.0.join("environment.stdout")).unwrap();
    let names: BTreeSet<&str> = seen
        .lines()
        .filter_map(|line| line.split_once('=').map(|(name, _)| name))
        .collect();
    assert!(
        names.is_subset(&BTreeSet::from([
            "DECLARED", "PATH", "PWD", "SHLVL", "_", "OLDPWD"
        ])),
        "{names:?}"
    );
    assert!(names.contains("DECLARED") && !names.contains("HOME"));
}

/// Every Cargo step the host runs, a build's and a composition's resolution, compiles SQLite with
/// Rava.Database's options; a build without them could not open a database.
#[test]
fn every_host_cargo_configuration_sets_the_sqlite_compile_options() {
    let text = cargo_configuration_text(Path::new("/vendor/dir"));
    let configuration: toml::Value = toml::from_str(&text).unwrap();
    assert_eq!(
        configuration["env"]["LIBSQLITE3_FLAGS"].as_str(),
        Some(crate::database::SQLITE_FLAGS)
    );
    assert_eq!(
        configuration["source"]["rava-vendored"]["directory"].as_str(),
        Some("/vendor/dir")
    );
    assert_eq!(configuration["net"]["offline"].as_bool(), Some(true));
}
