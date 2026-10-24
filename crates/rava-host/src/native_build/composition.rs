//! Paired adapter compositions (Design 61 section 3; Design 111, decision 4
//! and implementation notes).
//!
//! A composition is one Cargo workspace the host generates: the adapters'
//! bindings crates, the static dispatcher (`set`), the composed runtime
//! archive (`runtime`, rava-runtime with the dispatcher and the
//! `rava_adapter_set_<digest>` guard, or `rava_adapter_qualification_<digest>`
//! in a qualification campaign) and the reference runner (`runner`). Its
//! Cargo.lock is resolved on the host against the SDK closure's vendored
//! packages without running any build code, and its plan stages the generated
//! files, each adapter crate's declared files and the SDK closure as a
//! verified tree. The builder then runs one host-owned Cargo step.
use super::{
    InputSources, TreeSource,
    bindings::{self, ComposedAdapter},
    cargo, host_failure, tools,
    trust_root::{INVENTORIES_DIRECTORY, TrustRoot},
};
use rava_source::{
    native::*,
    package_identity::{Digest, ModuleId},
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
};

/// The staging paths a composition uses.
const SDK_ALIAS: &str = "sdk";
fn adapter_alias(index: usize) -> String {
    format!("adapter-{index}")
}

/// One adapter of a composition, with what its bindings and crate need.
#[derive(Clone, Debug)]
pub struct CompositionAdapter {
    pub owner: ModuleId,
    pub descriptor: Descriptor,
    pub descriptor_digest: Digest,
    pub representations: Vec<Representation>,
    /// The Admission or QualificationCampaign digest it is composed under.
    pub basis: Digest,
    pub native_closure: Digest,
    pub prerequisites: Digest,
    /// The package root and the adapter crate's directory in it.
    pub root: PathBuf,
    pub crate_directory: String,
    /// The adapter crate's declared files, relative to the package root.
    pub files: BTreeMap<String, FileIdentity>,
}

/// Design 61's AdapterSetDigest preimage.
#[derive(Serialize)]
struct AdapterSetRecord<'a> {
    schema: &'static str,
    version: u64,
    toolchain: &'a Digest,
    sdk: &'a Digest,
    target: &'a str,
    engines: [&'static str; 2],
    qualification: bool,
    adapters: Vec<AdapterSetEntry<'a>>,
}
#[derive(Serialize)]
struct AdapterSetEntry<'a> {
    descriptor: &'a Digest,
    basis: &'a Digest,
    prerequisites: &'a Digest,
    build_plans: Vec<&'a Digest>,
    native_closure: &'a Digest,
}

/// The AdapterSetDigest of adapters in table order. A qualification
/// composition and an admitted one never share a digest.
pub fn adapter_set_digest(
    adapters: &[CompositionAdapter],
    target: &str,
    qualification: bool,
) -> Result<Digest, NativeError> {
    let first = adapters.first().ok_or_else(|| {
        NativeError::new(
            NativeReason::InvalidConfiguration,
            "a composition needs at least one adapter",
        )
    })?;
    let record = AdapterSetRecord {
        schema: "rava.native.adapter-set",
        version: 1,
        toolchain: &first.descriptor.sdk.toolchain_digest,
        sdk: &first.descriptor.sdk.source_digest,
        target,
        engines: ["native", "reference"],
        qualification,
        adapters: adapters
            .iter()
            .map(|adapter| AdapterSetEntry {
                descriptor: &adapter.descriptor_digest,
                basis: &adapter.basis,
                prerequisites: &adapter.prerequisites,
                build_plans: adapter
                    .descriptor
                    .recipes
                    .iter()
                    .map(|recipe| &recipe.build_plan)
                    .collect(),
                native_closure: &adapter.native_closure,
            })
            .collect(),
    };
    if adapters.iter().any(|adapter| {
        adapter.descriptor.sdk.toolchain_digest != first.descriptor.sdk.toolchain_digest
            || adapter.descriptor.sdk.source_digest != first.descriptor.sdk.source_digest
    }) {
        return Err(NativeError::new(
            NativeReason::InvalidConfiguration,
            "every adapter of a composition is derived for the same toolchain and SDK",
        ));
    }
    Ok(encode_with_digest(&record, 1 << 20)?.1)
}

/// What one composition builds.
pub struct CompositionRequest<'a> {
    pub trust: &'a TrustRoot,
    pub digest: &'a Digest,
    pub qualification: bool,
    pub configuration_digest: &'a Digest,
    pub target: &'a str,
    pub release: bool,
    pub adapters: &'a [CompositionAdapter],
    /// A new host-owned directory for the generated workspace.
    pub directory: &'a Path,
}

/// A composition ready to build.
pub struct PreparedComposition {
    pub plan: ExecutablePlan,
    pub plan_digest: Digest,
    pub sources: InputSources,
    pub outputs: Vec<Output>,
    pub archive: String,
    pub runner: String,
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), NativeError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            NativeError::new(NativeReason::PublicationFailed, error.to_string())
        })?;
    }
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|error| {
            NativeError::new(
                NativeReason::PublicationFailed,
                format!("cannot write {}: {error}", path.display()),
            )
        })
}

fn toml_string(text: &str) -> String {
    serde_json::to_string(text).expect("JSON strings are TOML basic strings")
}

/// The adapter crate's package name, from its Cargo.toml.
fn adapter_package(adapter: &CompositionAdapter) -> Result<String, NativeError> {
    let manifest = if adapter.crate_directory.is_empty() {
        "Cargo.toml".to_string()
    } else {
        format!("{}/Cargo.toml", adapter.crate_directory)
    };
    let text = fs::read_to_string(adapter.root.join(&manifest)).map_err(|error| {
        NativeError::new(
            NativeReason::InputsMissing,
            format!("cannot read the adapter crate's {manifest}: {error}"),
        )
    })?;
    let value: toml::Value = toml::from_str(&text).map_err(|error| {
        NativeError::new(
            NativeReason::InvalidConfiguration,
            format!("the adapter crate's {manifest} is not valid TOML: {error}"),
        )
    })?;
    let name = value
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
        .ok_or_else(|| {
            NativeError::new(
                NativeReason::InvalidConfiguration,
                format!("the adapter crate's {manifest} has no package name"),
            )
        })?;
    let library = value
        .get("lib")
        .and_then(|lib| lib.get("name"))
        .and_then(toml::Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| bindings::library_name(name));
    Ok(format!("{name}\0{library}"))
}

/// Generate the composition's workspace into `request.directory`.
fn generate(request: &CompositionRequest<'_>) -> Result<(), NativeError> {
    let directory = request.directory;
    if directory.exists() {
        return Err(NativeError::new(
            NativeReason::PublicationFailed,
            format!("{} already exists", directory.display()),
        ));
    }
    let digest = request.digest.as_str();
    let mut members = vec![
        "\"set\"".to_string(),
        "\"runtime\"".into(),
        "\"runner\"".into(),
    ];
    // Select the same patched packages as the SDK and Rava workspace.
    let mut patches = String::from(
        "rava-adapter-sdk = { path = \"../dependency/sdk/crates/rava-adapter-sdk\" }\nlibsqlite3-sys = { path = \"../dependency/sdk/third-party/libsqlite3-sys\" }\nimage-webp = { path = \"../dependency/sdk/third-party/image-webp\" }\nzune-jpeg = { path = \"../dependency/sdk/third-party/zune-jpeg\" }\n",
    );
    let mut set_dependencies = String::from("rava-adapter-sdk = \"1\"\n");
    let mut composed = Vec::with_capacity(request.adapters.len());
    for (index, adapter) in request.adapters.iter().enumerate() {
        let generated = bindings::bindings(&adapter.descriptor, &adapter.representations)?;
        let key = &adapter.descriptor.adapter_key;
        write_new(
            &directory.join(format!("bindings/{key}/Cargo.toml")),
            generated.manifest.as_bytes(),
        )?;
        write_new(
            &directory.join(format!("bindings/{key}/src/lib.rs")),
            generated.source.as_bytes(),
        )?;
        members.push(toml_string(&format!("bindings/{key}")));
        patches.push_str(&format!(
            "{} = {{ path = {} }}\n",
            generated.package,
            toml_string(&format!("bindings/{key}"))
        ));
        let names = adapter_package(adapter)?;
        let (package, library) = names.split_once('\0').expect("package and library");
        let crate_path = if adapter.crate_directory.is_empty() {
            format!("../../dependency/{}", adapter_alias(index))
        } else {
            format!(
                "../../dependency/{}/{}",
                adapter_alias(index),
                adapter.crate_directory
            )
        };
        set_dependencies.push_str(&format!(
            "{} = \"1\"\n{package} = {{ path = {} }}\n",
            generated.package,
            toml_string(&crate_path)
        ));
        composed.push(ComposedAdapter {
            bindings_library: bindings::library_name(&generated.package),
            adapter_library: library.to_string(),
        });
    }
    let profiles = "[profile.dev]\ndebug = \"line-tables-only\"\nincremental = false\n\n[profile.release]\noverflow-checks = true\nstrip = \"debuginfo\"\n";
    write_new(
        &directory.join("Cargo.toml"),
        format!(
            "# Generated composition {digest} (Design 111). Do not edit.\n[workspace]\nmembers = [{}]\nresolver = \"3\"\n\n[patch.crates-io]\n{patches}\n{profiles}",
            members.join(", ")
        )
        .as_bytes(),
    )?;
    write_new(
        &directory.join("set/Cargo.toml"),
        format!(
            "[package]\nname = \"rava-adapter-set\"\nversion = \"1.0.0\"\nedition = \"2024\"\npublish = false\n\n[lib]\npath = \"src/lib.rs\"\n\n[dependencies]\n{set_dependencies}"
        )
        .as_bytes(),
    )?;
    write_new(
        &directory.join("set/src/lib.rs"),
        bindings::dispatcher(digest, request.qualification, &composed).as_bytes(),
    )?;
    let guard = if request.qualification {
        format!("rava_adapter_qualification_{digest}")
    } else {
        format!("rava_adapter_set_{digest}")
    };
    write_new(
        &directory.join("runtime/Cargo.toml"),
        b"[package]\nname = \"rava-composed-runtime\"\nversion = \"1.0.0\"\nedition = \"2024\"\npublish = false\n\n[lib]\npath = \"src/lib.rs\"\ncrate-type = [\"staticlib\"]\n\n[dependencies]\nrava-runtime = { path = \"../../dependency/sdk/crates/rava-runtime\" }\nrava-adapter-set = { path = \"../set\" }\n",
    )?;
    write_new(
        &directory.join("runtime/src/lib.rs"),
        format!(
            "//! The composed runtime archive for adapter set {digest}. Do not edit.\npub use rava_runtime;\n\n/// Native entry code calls this guard before module initialization; it\n/// installs the composed dispatcher and runs no adapter code.\n#[unsafe(no_mangle)]\npub extern \"C\" fn {guard}() {{\n    if rava_runtime::adapters::register(&rava_adapter_set::SET).is_err() {{\n        std::process::abort();\n    }}\n}}\n"
        )
        .as_bytes(),
    )?;
    write_new(
        &directory.join("runner/Cargo.toml"),
        b"[package]\nname = \"rava-reference-runner\"\nversion = \"1.0.0\"\nedition = \"2024\"\npublish = false\n\n[[bin]]\nname = \"rava-reference-runner\"\npath = \"src/main.rs\"\n\n[dependencies]\nrava-adapter-sdk = \"1\"\nrava-adapter-set = { path = \"../set\" }\n",
    )?;
    write_new(
        &directory.join("runner/src/main.rs"),
        format!(
            "//! The reference runner for adapter set {digest}. Do not edit.\nfn main() {{\n    rava_adapter_sdk::serve::serve(&rava_adapter_set::SET)\n}}\n"
        )
        .as_bytes(),
    )?;
    Ok(())
}

/// Every regular file under `root`, relative and sorted, with its identity.
fn inventory(root: &Path) -> Result<BTreeMap<String, FileIdentity>, NativeError> {
    let mut files = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).map_err(|error| host_failure(error.to_string()))? {
            let entry = entry.map_err(|error| host_failure(error.to_string()))?;
            let kind = entry
                .file_type()
                .map_err(|error| host_failure(error.to_string()))?;
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                let bytes =
                    fs::read(entry.path()).map_err(|error| host_failure(error.to_string()))?;
                let relative = entry
                    .path()
                    .strip_prefix(root)
                    .expect("under the root")
                    .to_string_lossy()
                    .into_owned();
                files.insert(
                    relative,
                    FileIdentity {
                        length: bytes.len() as u64,
                        digest: digest_bytes(&bytes),
                    },
                );
            }
        }
    }
    Ok(files)
}

/// Resolve the composition's Cargo.lock and selected packages on the host:
/// Cargo reads manifests only, offline, against the SDK's vendored packages.
fn resolve(
    request: &CompositionRequest<'_>,
    sdk_root: &Path,
) -> Result<Vec<SelectedPackage>, NativeError> {
    let trust = request.trust;
    let host = trust.host_tools()?;
    let rust = BTreeMap::from([
        ("cargo".to_string(), host.rust_toolchain.inventory.clone()),
        ("rustc".to_string(), host.rust_toolchain.inventory.clone()),
    ]);
    let verified = tools::verify(trust, &rust)?;
    let scratch = tempdir(request.directory)?;
    let inputs = scratch.join("inputs");
    let dependency = inputs.join("dependency");
    fs::create_dir_all(&dependency).map_err(|error| host_failure(error.to_string()))?;
    let link = |target: &Path, name: &Path| {
        std::os::unix::fs::symlink(target, name).map_err(|error| host_failure(error.to_string()))
    };
    link(request.directory, &inputs.join("own"))?;
    link(sdk_root, &dependency.join(SDK_ALIAS))?;
    for (index, adapter) in request.adapters.iter().enumerate() {
        link(&adapter.root, &dependency.join(adapter_alias(index)))?;
    }
    let home = scratch.join("cargo-home");
    fs::create_dir_all(&home).map_err(|error| host_failure(error.to_string()))?;
    fs::write(
        home.join("config.toml"),
        super::staging::cargo_configuration_text(&dependency.join(SDK_ALIAS).join("vendor")),
    )
    .map_err(|error| host_failure(error.to_string()))?;
    let manifest = inputs.join("own/Cargo.toml");
    let run = |arguments: &[&str]| -> Result<Vec<u8>, NativeError> {
        let output = Command::new(&verified.executables["cargo"])
            .args(arguments)
            .arg("--manifest-path")
            .arg(&manifest)
            .env_clear()
            .env("HOME", &scratch)
            .env("CARGO_HOME", &home)
            .env("RUSTC", &verified.executables["rustc"])
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "C")
            .current_dir(&scratch)
            .output()
            .map_err(|error| host_failure(format!("cannot run cargo: {error}")))?;
        if !output.status.success() {
            return Err(NativeError::new(
                NativeReason::BuildFailed,
                format!(
                    "cargo {} failed while resolving the composition: {}",
                    arguments.first().copied().unwrap_or(""),
                    String::from_utf8_lossy(&output.stderr)
                ),
            ));
        }
        Ok(output.stdout)
    };
    run(&["generate-lockfile", "--offline"])?;
    let metadata = run(&[
        "metadata",
        "--format-version",
        "1",
        "--frozen",
        "--offline",
        "--filter-platform",
        request.target,
    ])?;
    let lock = fs::read_to_string(request.directory.join("Cargo.lock"))
        .map_err(|error| host_failure(error.to_string()))?;
    let selected = cargo::selected_packages(&metadata, &lock)?;
    let _ = fs::remove_dir_all(&scratch);
    Ok(selected.into_iter().collect())
}

/// A fresh scratch directory beside the composition directory.
fn tempdir(beside: &Path) -> Result<PathBuf, NativeError> {
    let parent = beside.parent().unwrap_or(Path::new("/"));
    for attempt in 0..100u32 {
        let path = parent.join(format!(
            ".rava-composition-resolve-{}-{attempt}",
            std::process::id()
        ));
        if fs::create_dir(&path).is_ok() {
            return Ok(path);
        }
    }
    Err(host_failure("cannot create a resolution directory"))
}

/// Generate, resolve and plan one composition.
pub fn prepare(request: &CompositionRequest<'_>) -> Result<PreparedComposition, NativeError> {
    let trust = request.trust;
    let host = trust.host_tools()?;
    let sdk = &host.sdk;
    let first = request.adapters.first().ok_or_else(|| {
        NativeError::new(
            NativeReason::InvalidConfiguration,
            "a composition needs at least one adapter",
        )
    })?;
    if first.descriptor.sdk.source_digest != sdk.inventory {
        return Err(NativeError::new(
            NativeReason::Integrity,
            "the adapters were derived for another adapter SDK than the host provides",
        ));
    }
    let bytes = trust.addressed(
        INVENTORIES_DIRECTORY,
        &sdk.inventory,
        MAX_INVENTORY_RECORD_BYTES,
    )?;
    let (sdk_inventory, _) = SdkInventory::read(&bytes)?;
    let sdk_root = PathBuf::from(&sdk.root);
    generate(request)?;
    let selected = resolve(request, &sdk_root)?;
    let own = inventory(request.directory)?;
    // Staged objects: the generated workspace and each adapter crate's files.
    let mut objects = Vec::new();
    let mut rows = Vec::new();
    for (path, file) in &own {
        let staged = format!("{STAGING_INPUTS_OWN}/{path}");
        rows.push(InventoryRow {
            path: staged.clone(),
            length: file.length,
            digest: file.digest.clone(),
        });
        objects.push(StagedInput::Object(StagedObject {
            path: staged,
            digest: file.digest.clone(),
        }));
    }
    let mut dependencies = BTreeMap::new();
    for (index, adapter) in request.adapters.iter().enumerate() {
        let alias = adapter_alias(index);
        for (path, file) in &adapter.files {
            let staged = format!("{STAGING_INPUTS_DEPENDENCY}/{alias}/{path}");
            rows.push(InventoryRow {
                path: staged.clone(),
                length: file.length,
                digest: file.digest.clone(),
            });
            objects.push(StagedInput::Object(StagedObject {
                path: staged,
                digest: file.digest.clone(),
            }));
        }
        dependencies.insert(alias, adapter.root.clone());
    }
    rows.sort();
    let tree_path = format!("{STAGING_INPUTS_DEPENDENCY}/{SDK_ALIAS}");
    let vendor_index = sdk_inventory
        .files
        .iter()
        .find(|file| file.path == "vendor/index.json")
        .ok_or_else(|| {
            NativeError::new(
                NativeReason::InputsMissing,
                "the adapter SDK has no vendor/index.json",
            )
        })?;
    let object = |path: &str| -> Result<StagedInput, NativeError> {
        let file = own
            .get(path)
            .ok_or_else(|| host_failure(format!("{path} was not generated")))?;
        Ok(StagedInput::Object(StagedObject {
            path: format!("{STAGING_INPUTS_OWN}/{path}"),
            digest: file.digest.clone(),
        }))
    };
    let profile = if request.release { "release" } else { "debug" };
    let archive = format!(
        "{STAGING_WORK}/target/{}/{profile}/librava_composed_runtime.a",
        request.target
    );
    let runner = format!(
        "{STAGING_WORK}/target/{}/{profile}/rava-reference-runner",
        request.target
    );
    let mut inputs = objects;
    inputs.push(StagedInput::Tree(StagedTree {
        path: tree_path.clone(),
        inventory: sdk.inventory.clone(),
    }));
    let plan_tools = host.plan_tools();
    let tools_used: BTreeMap<String, Digest> = ["ar", "cargo", "cc", "rustc"]
        .iter()
        .map(|key| (key.to_string(), plan_tools[*key].clone()))
        .collect();
    #[derive(Serialize)]
    struct CompositionRecipe<'a> {
        schema: &'static str,
        version: u64,
        adapter_set: &'a Digest,
        qualification: bool,
        target: &'a str,
        release: bool,
    }
    let recipe_digest = encode_with_digest(
        &CompositionRecipe {
            schema: "rava.native.composition-recipe",
            version: 1,
            adapter_set: request.digest,
            qualification: request.qualification,
            target: request.target,
            release: request.release,
        },
        1 << 16,
    )?
    .1;
    let bindings_rows: Vec<InventoryRow> = rows
        .iter()
        .filter(|row| {
            row.path
                .starts_with(&format!("{STAGING_INPUTS_OWN}/bindings/"))
        })
        .cloned()
        .collect();
    let plan = ExecutablePlan {
        schema: PLAN_SCHEMA.into(),
        version: 1,
        recipe_digest,
        configuration_digest: request.configuration_digest.clone(),
        owner: first.owner.clone(),
        input_inventory_digest: inventory_digest(&rows),
        generated_bindings_digest: inventory_digest(&bindings_rows),
        tool_inventory_digest: tool_inventory_digest(&tools_used),
        steps: vec![ExpandedStep {
            key: "compose".into(),
            after: Vec::new(),
            tool: ToolRef {
                key: "cargo".into(),
                digest: tools_used["cargo"].clone(),
            },
            argv: Vec::new(),
            cwd: STAGING_WORK.into(),
            environment: Vec::new(),
            inputs,
            outputs: vec![archive.clone(), runner.clone()],
            cargo: Some(ExpandedCargo {
                manifest: object("Cargo.toml")?,
                lock: object("Cargo.lock")?,
                vendor_index: StagedInput::Object(StagedObject {
                    path: format!("{tree_path}/vendor/index.json"),
                    digest: vendor_index.digest.clone(),
                }),
                packages: vec![
                    "rava-composed-runtime".into(),
                    "rava-reference-runner".into(),
                ],
                features: Vec::new(),
                default_features: true,
                selected_packages: selected,
            }),
        }],
        limits: BuildLimits {
            steps: 1,
            processes: 1024,
            concurrent_processes: 6,
            cpu_seconds: 3600,
            elapsed_seconds: 1800,
            memory_bytes: 8 << 30,
            // A development composition stages about 1.5 GB (4 October
            // 2026); half the host's 4 GiB ceiling leaves room to grow.
            staging_bytes: 3 << 30,
            log_bytes: 16 << 20,
            output_bytes: 1 << 30,
        },
    };
    let (_, plan_digest) = plan.encode()?;
    let relative = |path: &str| {
        path.strip_prefix(&format!("{STAGING_WORK}/"))
            .unwrap_or(path)
            .to_string()
    };
    Ok(PreparedComposition {
        outputs: vec![
            Output {
                path: relative(&archive),
                kind: OutputKind::StaticArchive,
                max_bytes: 768 << 20,
            },
            Output {
                path: relative(&runner),
                kind: OutputKind::Executable,
                max_bytes: 256 << 20,
            },
        ],
        archive: relative(&archive),
        runner: relative(&runner),
        sources: InputSources {
            own: request.directory.to_path_buf(),
            dependencies,
            trees: BTreeMap::from([(
                sdk.inventory.clone(),
                TreeSource {
                    root: sdk_root,
                    files: sdk_inventory.files,
                },
            )]),
        },
        plan,
        plan_digest,
    })
}
