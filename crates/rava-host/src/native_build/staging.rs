//! Private staging for one build (Design 65 section 5): read-only copies of
//! the plan's verified inputs, tool shims, a private home, Cargo home and
//! temporary directory, logs, scratch work and the published outputs. No
//! source checkout path reaches a subprocess.
use super::{host_failure, tools::ToolSet};
use crate::hashing::Sha256;
use crate::source_files::native::Directory;
use rava_source::{native::*, package_identity::Digest};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::{self},
    io::{Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

/// Where a build's declared inputs come from: the owning package's root,
/// each direct dependency's root by alias, and each host-verified tree's root
/// and file inventory by inventory digest.
pub struct InputSources {
    pub own: PathBuf,
    pub dependencies: BTreeMap<String, PathBuf>,
    pub trees: BTreeMap<Digest, TreeSource>,
}

/// One host-verified tree: its root and the files its inventory lists.
pub struct TreeSource {
    pub root: PathBuf,
    pub files: Vec<ToolFile>,
}

pub struct Staging {
    pub root: PathBuf,
    pub work: PathBuf,
    pub home: PathBuf,
    pub cargo_home: PathBuf,
    pub temporary: PathBuf,
    pub bin: PathBuf,
    pub logs: PathBuf,
    pub outputs: PathBuf,
}

fn publication(detail: impl Into<String>) -> NativeError {
    NativeError::new(NativeReason::PublicationFailed, detail)
}
fn changed(detail: impl Into<String>) -> NativeError {
    NativeError::new(NativeReason::Integrity, detail)
}

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// The shim names each tool kind answers to. clang chooses C or C++ by the
/// name it runs under, and cctools' libtool acts as ranlib under that name.
pub fn shim_names(kind: &str) -> &'static [&'static str] {
    match kind {
        "cc" => &["cc", "clang"],
        "cxx" => &["c++", "clang++"],
        "ar" => &["ar"],
        "ranlib" => &["ranlib"],
        "cargo" => &["cargo"],
        "rustc" => &["rustc"],
        _ => &[],
    }
}

impl Staging {
    /// Create a fresh run directory inside the output root, create-only.
    pub fn create(output_root: &Path, plan: &Digest, seconds: u64) -> Result<Self, NativeError> {
        let name = format!(
            "{}-{seconds}-{}-{}",
            &plan.as_str()[..16],
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        );
        let root = output_root.join(name);
        let make = |path: &Path| {
            fs::create_dir(path)
                .and_then(|()| fs::set_permissions(path, fs::Permissions::from_mode(0o700)))
                .map_err(|error| publication(format!("cannot create {}: {error}", path.display())))
        };
        make(&root)?;
        let staging = Self {
            work: root.join(STAGING_WORK),
            home: root.join("home"),
            cargo_home: root.join("cargo-home"),
            temporary: root.join("tmp"),
            bin: root.join("bin"),
            logs: root.join("logs"),
            outputs: root.join("outputs"),
            root,
        };
        for path in [
            staging.root.join("inputs"),
            staging.work.clone(),
            staging.home.clone(),
            staging.cargo_home.clone(),
            staging.temporary.clone(),
            staging.bin.clone(),
            staging.logs.clone(),
            staging.outputs.clone(),
        ] {
            make(&path)?;
        }
        Ok(staging)
    }

    /// Copy every staged object of the plan from its declared source, checking
    /// each copy's SHA-256 against the plan. Returns the bytes staged.
    pub fn stage_inputs(
        &self,
        plan: &ExecutablePlan,
        sources: &InputSources,
    ) -> Result<u64, NativeError> {
        let mut total = 0u64;
        let mut roots: BTreeMap<PathBuf, Directory> = BTreeMap::new();
        // Trees first: every listed file, digest-checked, keeping its mode.
        let mut staged: BTreeMap<String, Digest> = BTreeMap::new();
        for tree in plan.trees() {
            let source = sources.trees.get(&tree.inventory).ok_or_else(|| {
                changed(format!(
                    "the plan stages tree {}, which the host does not provide",
                    tree.inventory.as_str()
                ))
            })?;
            let directory = Directory::open_absolute(&source.root).map_err(|error| {
                changed(format!(
                    "cannot open tree {}: {error}",
                    source.root.display()
                ))
            })?;
            for file in &source.files {
                let path = format!("{}/{}", tree.path, file.path);
                total += copy_checked(
                    &directory,
                    &file.path,
                    &self.root.join(&path),
                    &file.digest,
                    file.executable,
                )?;
                staged.insert(path, file.digest.clone());
            }
        }
        for object in plan.objects() {
            if let Some(digest) = staged.get(&object.path) {
                if digest != &object.digest {
                    return Err(changed(format!(
                        "{} differs from its tree's inventory",
                        object.path
                    )));
                }
                continue;
            }
            let (root, relative) = source_of(&object.path, sources)?;
            if !roots.contains_key(&root) {
                let directory = Directory::open_absolute(&root).map_err(|error| {
                    changed(format!(
                        "cannot open package root {}: {error}",
                        root.display()
                    ))
                })?;
                roots.insert(root.clone(), directory);
            }
            let mut file = roots[&root]
                .open_regular(Path::new(&relative))
                .map_err(|error| {
                    changed(format!("cannot open native input {relative}: {error}"))
                })?;
            let destination = self.root.join(&object.path);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).map_err(|error| {
                    publication(format!("cannot stage {}: {error}", object.path))
                })?;
            }
            let mut output = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(&destination)
                .map_err(|error| publication(format!("cannot stage {}: {error}", object.path)))?;
            let mut hasher = Sha256::new();
            let mut buffer = vec![0u8; 1 << 16];
            loop {
                let count = file.read(&mut buffer).map_err(|error| {
                    changed(format!("cannot read native input {relative}: {error}"))
                })?;
                if count == 0 {
                    break;
                }
                hasher.update(&buffer[..count]);
                output.write_all(&buffer[..count]).map_err(|error| {
                    publication(format!("cannot stage {}: {error}", object.path))
                })?;
                total += count as u64;
            }
            if hasher.finish_hex() != object.digest.as_str() {
                return Err(changed(format!(
                    "native input {relative} changed after the plan was derived (source_changed)"
                )));
            }
            drop(output);
            fs::set_permissions(&destination, fs::Permissions::from_mode(0o444))
                .map_err(|error| publication(format!("cannot seal {}: {error}", object.path)))?;
        }
        seal_directories(&self.root.join("inputs"))?;
        Ok(total)
    }

    /// Symbolic links named after each tool, pointing at its verified executable.
    pub fn shims(&self, tools: &ToolSet) -> Result<BTreeMap<String, PathBuf>, NativeError> {
        let mut result = BTreeMap::new();
        for (kind, executable) in &tools.executables {
            let names = shim_names(kind);
            for name in names {
                let link = self.bin.join(name);
                std::os::unix::fs::symlink(executable, &link).map_err(|error| {
                    publication(format!("cannot create the {name} shim: {error}"))
                })?;
            }
            result.insert(kind.clone(), self.bin.join(names[0]));
        }
        Ok(result)
    }

    /// The only Cargo configuration a build sees (`cargo_configuration_text`).
    pub fn cargo_configuration(&self, vendor: &Path) -> Result<(), NativeError> {
        let text = cargo_configuration_text(vendor);
        let path = self.cargo_home.join("config.toml");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o400)
            .open(&path)
            .map_err(|error| {
                publication(format!("cannot write the Cargo configuration: {error}"))
            })?;
        file.write_all(text.as_bytes())
            .map_err(|error| publication(format!("cannot write the Cargo configuration: {error}")))
    }

    /// The complete environment of one step: the host's reserved values, then
    /// the step's own public entries. Nothing is inherited.
    pub fn environment(
        &self,
        shims: &BTreeMap<String, PathBuf>,
        tools: &ToolSet,
        step: &[EnvironmentEntry],
    ) -> Vec<(OsString, OsString)> {
        let mut environment: Vec<(OsString, OsString)> = vec![
            ("HOME".into(), self.home.clone().into()),
            ("CARGO_HOME".into(), self.cargo_home.clone().into()),
            ("CARGO_TARGET_DIR".into(), self.work.join("target").into()),
            ("TMPDIR".into(), self.temporary.clone().into()),
            ("LANG".into(), "C".into()),
            ("LC_ALL".into(), "C".into()),
            ("TZ".into(), "UTC".into()),
            ("PATH".into(), self.bin.clone().into()),
            ("SDKROOT".into(), tools.sysroot.clone().into()),
        ];
        for (kind, variable) in [
            ("cc", "CC"),
            ("cxx", "CXX"),
            ("ar", "AR"),
            ("ranlib", "RANLIB"),
            ("cargo", "CARGO"),
            ("rustc", "RUSTC"),
        ] {
            if let Some(shim) = shims.get(kind) {
                environment.push((variable.into(), shim.clone().into()));
            }
        }
        for entry in step {
            environment.push((entry.name.clone().into(), entry.value.clone().into()));
        }
        environment
    }
}

/// Copy one file from a pinned directory create-only, checking its digest.
fn copy_checked(
    directory: &Directory,
    relative: &str,
    destination: &Path,
    digest: &Digest,
    executable: bool,
) -> Result<u64, NativeError> {
    let mut file = directory
        .open_regular(Path::new(relative))
        .map_err(|error| changed(format!("cannot open {relative}: {error}")))?;
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| publication(format!("cannot stage {relative}: {error}")))?;
    }
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(destination)
        .map_err(|error| publication(format!("cannot stage {relative}: {error}")))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    let mut total = 0u64;
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|error| changed(format!("cannot read {relative}: {error}")))?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        output
            .write_all(&buffer[..count])
            .map_err(|error| publication(format!("cannot stage {relative}: {error}")))?;
        total += count as u64;
    }
    if hasher.finish_hex() != digest.as_str() {
        return Err(changed(format!(
            "{relative} differs from its inventory (source_changed)"
        )));
    }
    drop(output);
    fs::set_permissions(
        destination,
        fs::Permissions::from_mode(if executable { 0o555 } else { 0o444 }),
    )
    .map_err(|error| publication(format!("cannot seal {relative}: {error}")))?;
    Ok(total)
}

/// Map a staging path to its source root and relative path.
fn source_of(path: &str, sources: &InputSources) -> Result<(PathBuf, String), NativeError> {
    if let Some(relative) = path.strip_prefix(&format!("{STAGING_INPUTS_OWN}/")) {
        return Ok((sources.own.clone(), relative.into()));
    }
    if let Some(rest) = path.strip_prefix(&format!("{STAGING_INPUTS_DEPENDENCY}/"))
        && let Some((alias, relative)) = rest.split_once('/')
    {
        let root = sources.dependencies.get(alias).ok_or_else(|| {
            NativeError::new(
                NativeReason::InputsMissing,
                format!("the plan reads dependency {alias}, which the package does not have"),
            )
        })?;
        return Ok((root.clone(), relative.into()));
    }
    Err(host_failure(format!(
        "staged path {path} has no declared source"
    )))
}

fn seal_directories(path: &Path) -> Result<(), NativeError> {
    for entry in fs::read_dir(path).map_err(|error| publication(error.to_string()))? {
        let entry = entry.map_err(|error| publication(error.to_string()))?;
        if entry
            .file_type()
            .map_err(|error| publication(error.to_string()))?
            .is_dir()
        {
            seal_directories(&entry.path())?;
        }
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o555))
        .map_err(|error| publication(format!("cannot seal {}: {error}", path.display())))
}

/// Remove a staging tree, restoring write permission on sealed directories.
pub fn remove_tree(path: &Path) {
    fn writable(path: &Path) {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    writable(&entry.path());
                }
            }
        }
    }
    writable(path);
    let _ = fs::remove_dir_all(path);
}

pub fn tree_size(path: &Path) -> u64 {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return 0;
    };
    if !metadata.is_dir() {
        return metadata.len();
    }
    fs::read_dir(path)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| tree_size(&entry.path()))
                .sum()
        })
        .unwrap_or(0)
}

/// The Cargo configuration of every host-run Cargo step, a build's or a composition's
/// resolution: offline, with crates.io replaced by `vendor`, and SQLite's compile options.
pub(crate) fn cargo_configuration_text(vendor: &Path) -> String {
    format!(
        "[source.crates-io]\nreplace-with = \"rava-vendored\"\n\n[source.rava-vendored]\ndirectory = {}\n\n[net]\noffline = true\n\n[env]\nLIBSQLITE3_FLAGS = {}\n",
        toml_string(&vendor.to_string_lossy()),
        toml_string(crate::database::SQLITE_FLAGS)
    )
}

fn toml_string(text: &str) -> String {
    let mut quoted = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            control if control.is_control() => {
                quoted.push_str(&format!("\\u{:04X}", control as u32))
            }
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}
