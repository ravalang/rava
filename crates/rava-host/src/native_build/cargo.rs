//! Host-owned Cargo invocation (Design 65 section 5). A Cargo step takes no
//! authored arguments: the host checks the vendored sources against
//! Cargo.lock, compares `cargo metadata`'s selected closure with the recipe's
//! declared packages before compiling, runs `cargo build` offline with one
//! job, and validates the link instructions build scripts emit.
use rava_source::native::*;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ffi::OsString,
    path::{Path, PathBuf},
};

fn closure(detail: impl Into<String>) -> NativeError {
    NativeError::new(NativeReason::BuildFailed, detail)
}

struct LockedPackage {
    name: String,
    version: String,
    registry: bool,
    checksum: Option<String>,
}

fn locked_packages(lock: &str) -> Result<Vec<LockedPackage>, NativeError> {
    let value: toml::Value = toml::from_str(lock)
        .map_err(|error| closure(format!("Cargo.lock is not valid TOML: {error}")))?;
    let mut result = Vec::new();
    for package in value
        .get("package")
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
    {
        let text = |key: &str| {
            package
                .get(key)
                .and_then(|v| v.as_str())
                .map(str::to_string)
        };
        let (Some(name), Some(version)) = (text("name"), text("version")) else {
            return Err(closure("Cargo.lock has a package without name or version"));
        };
        let source = text("source");
        if source
            .as_deref()
            .is_some_and(|s| !s.starts_with("registry+"))
        {
            return Err(closure(format!(
                "Cargo.lock package {name} {version} comes from a non-registry source"
            )));
        }
        result.push(LockedPackage {
            name,
            version,
            registry: source.is_some(),
            checksum: text("checksum"),
        });
    }
    Ok(result)
}

/// The vendored sources match Cargo.lock exactly: every registry package is
/// vendored with its locked checksum, and nothing else is.
pub fn check_vendor(staging: &Path, cargo: &ExpandedCargo) -> Result<PathBuf, NativeError> {
    let index_path = staging.join(cargo.vendor_index.path());
    let vendor = index_path
        .parent()
        .ok_or_else(|| closure("the vendor index has no directory"))?
        .to_path_buf();
    let index_bytes = std::fs::read(&index_path)
        .map_err(|error| closure(format!("cannot read the vendor index: {error}")))?;
    let (index, _) = VendorIndex::read(&index_bytes)?;
    let lock = std::fs::read_to_string(staging.join(cargo.lock.path()))
        .map_err(|error| closure(format!("cannot read Cargo.lock: {error}")))?;
    let locked: BTreeSet<(String, String, String)> = locked_packages(&lock)?
        .into_iter()
        .filter(|package| package.registry)
        .map(|package| {
            let checksum = package.checksum.ok_or_else(|| {
                closure(format!(
                    "Cargo.lock has no checksum for {} {}",
                    package.name, package.version
                ))
            })?;
            Ok((package.name, package.version, checksum))
        })
        .collect::<Result<_, NativeError>>()?;
    let vendored: BTreeSet<(String, String, String)> = index
        .packages
        .iter()
        .map(|p| {
            (
                p.name.clone(),
                p.version.clone(),
                p.checksum.as_str().to_string(),
            )
        })
        .collect();
    if locked != vendored {
        return Err(closure(
            "the vendor index and Cargo.lock name different registry packages or checksums",
        ));
    }
    for (name, version, checksum) in &vendored {
        let record = vendor
            .join(format!("{name}-{version}"))
            .join(".cargo-checksum.json");
        let text = std::fs::read_to_string(&record).map_err(|_| {
            closure(format!(
                "vendored {name} {version} has no .cargo-checksum.json input"
            ))
        })?;
        let value: Value = serde_json::from_str(&text).map_err(|_| {
            closure(format!(
                "vendored {name} {version} has an invalid .cargo-checksum.json"
            ))
        })?;
        if value.get("package").and_then(Value::as_str) != Some(checksum.as_str()) {
            return Err(closure(format!(
                "vendored {name} {version} does not match its locked checksum"
            )));
        }
    }
    Ok(vendor)
}

fn selection_arguments(cargo: &ExpandedCargo, arguments: &mut Vec<OsString>) {
    if !cargo.features.is_empty() {
        arguments.push("--features".into());
        arguments.push(cargo.features.join(",").into());
    }
    if !cargo.default_features {
        arguments.push("--no-default-features".into());
    }
}

/// `cargo metadata` for the declared selection, filtered to the target.
pub fn metadata_arguments(staging: &Path, cargo: &ExpandedCargo, target: &str) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = vec![
        "metadata".into(),
        "--format-version".into(),
        "1".into(),
        "--frozen".into(),
        "--offline".into(),
        "--filter-platform".into(),
        target.into(),
        "--manifest-path".into(),
        staging.join(cargo.manifest.path()).into(),
    ];
    selection_arguments(cargo, &mut arguments);
    arguments
}

/// Design 65's exact build invocation.
pub fn build_arguments(
    staging: &Path,
    cargo: &ExpandedCargo,
    target: &str,
    release: bool,
) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = vec![
        "build".into(),
        "--manifest-path".into(),
        staging.join(cargo.manifest.path()).into(),
        "--frozen".into(),
        "--offline".into(),
        "--target".into(),
        target.into(),
        "--profile".into(),
        if release { "release" } else { "dev" }.into(),
        "--jobs".into(),
        "1".into(),
        "--message-format".into(),
        "json".into(),
    ];
    for package in &cargo.packages {
        arguments.push("--package".into());
        arguments.push(package.into());
    }
    selection_arguments(cargo, &mut arguments);
    arguments
}

/// The registry packages `cargo metadata` selects from the workspace members
/// through normal, build and proc-macro edges, with their roles, enabled
/// features and locked checksums.
pub fn selected_packages(
    metadata: &[u8],
    lock: &str,
) -> Result<BTreeSet<SelectedPackage>, NativeError> {
    let value: Value = serde_json::from_slice(metadata)
        .map_err(|_| closure("cargo metadata did not return JSON"))?;
    let checksums: BTreeMap<(String, String), String> = locked_packages(lock)?
        .into_iter()
        .filter_map(|p| p.checksum.map(|c| ((p.name, p.version), c)))
        .collect();
    let packages: BTreeMap<&str, &Value> = value["packages"]
        .as_array()
        .ok_or_else(|| closure("cargo metadata has no packages"))?
        .iter()
        .filter_map(|p| Some((p["id"].as_str()?, p)))
        .collect();
    let members: BTreeSet<&str> = value["workspace_members"]
        .as_array()
        .ok_or_else(|| closure("cargo metadata has no workspace members"))?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let nodes: BTreeMap<&str, &Value> = value["resolve"]["nodes"]
        .as_array()
        .ok_or_else(|| closure("cargo metadata has no resolve graph"))?
        .iter()
        .filter_map(|n| Some((n["id"].as_str()?, n)))
        .collect();
    let proc_macro = |id: &str| {
        packages.get(id).is_some_and(|p| {
            p["targets"].as_array().into_iter().flatten().any(|t| {
                t["kind"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|k| k.as_str() == Some("proc-macro"))
            })
        })
    };
    let mut selected: BTreeSet<SelectedPackage> = BTreeSet::new();
    let mut queue: VecDeque<(&str, PackageRole)> = members
        .iter()
        .map(|id| (*id, PackageRole::Target))
        .collect();
    let mut visited: BTreeSet<(&str, PackageRole)> = BTreeSet::new();
    while let Some((id, role)) = queue.pop_front() {
        if !visited.insert((id, role)) {
            continue;
        }
        let node = nodes
            .get(id)
            .ok_or_else(|| closure(format!("cargo metadata omits node {id}")))?;
        let package = packages
            .get(id)
            .ok_or_else(|| closure(format!("cargo metadata omits package {id}")))?;
        // Workspace members and path packages (a composition's SDK crates,
        // which a verified tree supplies) are not registry selections.
        if !members.contains(id) && !package["source"].is_null() {
            let name = package["name"].as_str().unwrap_or("").to_string();
            let version = package["version"].as_str().unwrap_or("").to_string();
            let checksum = checksums
                .get(&(name.clone(), version.clone()))
                .ok_or_else(|| {
                    closure(format!(
                        "{name} {version} is not a locked, vendored registry package"
                    ))
                })?;
            let mut features: Vec<String> = node["features"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f.as_str().map(str::to_string))
                .collect();
            features.sort();
            features.dedup();
            selected.insert(SelectedPackage {
                name,
                version,
                source_digest: rava_source::package_identity::Digest::parse(checksum)
                    .map_err(|_| closure("a Cargo.lock checksum is not a SHA-256 digest"))?,
                role,
                features,
            });
        }
        for dependency in node["deps"].as_array().into_iter().flatten() {
            let Some(next) = dependency["pkg"].as_str() else {
                continue;
            };
            for kind in dependency["dep_kinds"].as_array().into_iter().flatten() {
                let next_role = match (kind["kind"].as_str(), role) {
                    (Some("dev"), _) => continue,
                    (Some("build"), _) => PackageRole::Build,
                    (_, PackageRole::Target) if proc_macro(next) => PackageRole::ProcMacro,
                    (_, PackageRole::Target) => PackageRole::Target,
                    (_, PackageRole::Build | PackageRole::ProcMacro) => PackageRole::Build,
                };
                queue.push_back((next, next_role));
            }
        }
    }
    Ok(selected)
}

/// The selected closure in `cargo metadata` output equals the recipe's
/// declared packages: names, versions, locked checksums, roles and features.
pub fn check_closure(
    metadata: &[u8],
    staging: &Path,
    cargo: &ExpandedCargo,
) -> Result<(), NativeError> {
    let lock = std::fs::read_to_string(staging.join(cargo.lock.path()))
        .map_err(|error| closure(format!("cannot read Cargo.lock: {error}")))?;
    let selected = selected_packages(metadata, &lock)?;
    let declared: BTreeSet<SelectedPackage> = cargo.selected_packages.iter().cloned().collect();
    if declared != selected {
        let missing: Vec<String> = selected
            .difference(&declared)
            .map(|p| format!("{} {} ({})", p.name, p.version, p.role.as_str()))
            .collect();
        let extra: Vec<String> = declared
            .difference(&selected)
            .map(|p| format!("{} {} ({})", p.name, p.version, p.role.as_str()))
            .collect();
        return Err(closure(format!(
            "the Cargo closure differs from the declared selected packages; undeclared: [{}]; declared but not selected: [{}]",
            missing.join(", "),
            extra.join(", ")
        )));
    }
    Ok(())
}

/// Build scripts may only link libraries from staging or the declared
/// prerequisites; search paths must stay inside staging.
pub fn check_messages(
    stdout: &[u8],
    staging: &Path,
    prerequisites: &BTreeSet<String>,
) -> Result<(), NativeError> {
    for line in stdout
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let Ok(message) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if message["reason"].as_str() != Some("build-script-executed") {
            continue;
        }
        for path in message["linked_paths"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let path = path.split_once('=').map_or(path, |(_, rest)| rest);
            if !Path::new(path).starts_with(staging) {
                return Err(closure(format!(
                    "a build script added link search path {path} outside staging"
                )));
            }
        }
        for library in message["linked_libs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let (kind, name) = library.split_once('=').unwrap_or(("dylib", library));
            let name = name.split(':').next_back().unwrap_or(name);
            if kind.starts_with("static") {
                continue;
            }
            if !prerequisites.contains(name) {
                return Err(closure(format!(
                    "a build script links {kind} {name}, which the declaration lists as no prerequisite"
                )));
            }
        }
    }
    Ok(())
}
