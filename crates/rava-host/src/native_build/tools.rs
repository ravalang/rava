//! Verify the host's composition tools against their inventories before a
//! build uses them (Design 65 section 1; Design 110 decision 1). Every file an
//! inventory names must exist under its root as a regular file with the same
//! length, executable bit and SHA-256; a changed byte refuses the build. A
//! verification record keyed by each file's device, inode, size and change
//! times lets an unchanged tool skip rehashing; any metadata change hashes it
//! again. That record is host bookkeeping inside the trust boundary.
use super::trust_root::TrustRoot;
use crate::hashing::Sha256;
use crate::source_files::native::Directory;
use rava_source::{native::*, package_identity::Digest};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const VERIFIED_DIRECTORY: &str = "verified";
const VERIFIED_SCHEMA: &str = "rava.native.verified-inventory";

fn substituted(detail: impl Into<String>) -> NativeError {
    NativeError::new(NativeReason::Integrity, detail)
}

/// Verified executables and the SDK, ready for a build's tool shims.
#[derive(Debug)]
pub struct ToolSet {
    /// Tool kind to the absolute executable it runs.
    pub executables: BTreeMap<String, PathBuf>,
    pub sysroot: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Observed {
    path: String,
    device: u64,
    inode: u64,
    length: u64,
    mode: u32,
    modified: i64,
    modified_nanoseconds: i64,
    changed: i64,
    changed_nanoseconds: i64,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Verified {
    schema: String,
    version: u64,
    inventory: Digest,
    root: String,
    files: Vec<Observed>,
}

/// Verify every file of one inventory under `root`.
pub fn verify_files(
    trust: &TrustRoot,
    inventory: &Digest,
    root: &str,
    files: &[ToolFile],
) -> Result<(), NativeError> {
    let directory = Directory::open_absolute(Path::new(root))
        .map_err(|error| substituted(format!("cannot open tool root {root}: {error}")))?;
    let cached: Option<Verified> = trust
        .read_optional(
            &format!("{VERIFIED_DIRECTORY}/{}.json", inventory.as_str()),
            MAX_INVENTORY_RECORD_BYTES,
        )?
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .filter(|record: &Verified| record.inventory == *inventory && record.root == root);
    let mut observed = Vec::with_capacity(files.len());
    let mut all_cached = true;
    for (index, file) in files.iter().enumerate() {
        let opened = directory
            .open_regular(Path::new(&file.path))
            .map_err(|error| {
                substituted(format!(
                    "tool file {} is missing or not regular: {error}",
                    file.path
                ))
            })?;
        let metadata = opened.metadata().map_err(|error| {
            substituted(format!("cannot inspect tool file {}: {error}", file.path))
        })?;
        let executable = metadata.mode() & 0o111 != 0;
        if metadata.len() != file.length || executable != file.executable {
            return Err(substituted(format!(
                "tool file {} changed: length or executable bit differs from its inventory",
                file.path
            )));
        }
        let observation = Observed {
            path: file.path.clone(),
            device: metadata.dev(),
            inode: metadata.ino(),
            length: metadata.len(),
            mode: metadata.mode(),
            modified: metadata.mtime(),
            modified_nanoseconds: metadata.mtime_nsec(),
            changed: metadata.ctime(),
            changed_nanoseconds: metadata.ctime_nsec(),
        };
        let unchanged = cached
            .as_ref()
            .and_then(|record| record.files.get(index))
            .is_some_and(|previous| previous == &observation);
        if !unchanged {
            all_cached = false;
            let mut hasher = Sha256::new();
            let mut reader = opened.take(file.length + 1);
            let mut buffer = vec![0u8; 1 << 20];
            let mut total = 0u64;
            loop {
                let count = reader.read(&mut buffer).map_err(|error| {
                    substituted(format!("cannot read tool file {}: {error}", file.path))
                })?;
                if count == 0 {
                    break;
                }
                total += count as u64;
                hasher.update(&buffer[..count]);
            }
            if total != file.length || hasher.finish_hex() != file.digest.as_str() {
                return Err(substituted(format!(
                    "tool file {} differs from its inventory digest",
                    file.path
                )));
            }
        }
        observed.push(observation);
    }
    if !all_cached {
        let record = Verified {
            schema: VERIFIED_SCHEMA.into(),
            version: 1,
            inventory: inventory.clone(),
            root: root.into(),
            files: observed,
        };
        let bytes = encode_record(&record, MAX_INVENTORY_RECORD_BYTES)?;
        trust.replace(
            VERIFIED_DIRECTORY,
            &format!("{}.json", inventory.as_str()),
            &bytes,
        )?;
    }
    Ok(())
}

fn host_tool<'a>(tools: &'a HostTools, kind: &str) -> Result<&'a HostTool, NativeError> {
    match kind {
        "cargo" | "rustc" => Ok(&tools.rust_toolchain),
        _ => tools
            .tools
            .iter()
            .find(|tool| tool.key == kind)
            .ok_or_else(|| {
                NativeError::new(
                    NativeReason::InputsMissing,
                    format!("the host provides no {kind} tool"),
                )
            }),
    }
}

/// Verify the tools a plan uses, whose inventory digests the plan names.
pub fn verify(trust: &TrustRoot, used: &BTreeMap<String, Digest>) -> Result<ToolSet, NativeError> {
    let tools = trust.host_tools()?;
    let mut executables = BTreeMap::new();
    let mut verified: BTreeSet<Digest> = BTreeSet::new();
    for (kind, digest) in used {
        let tool = host_tool(tools, kind)?;
        if &tool.inventory != digest {
            return Err(substituted(format!(
                "the plan expects {kind} inventory {}, but the host now provides {}",
                digest.as_str(),
                tool.inventory.as_str()
            )));
        }
        let bytes = trust.addressed(INVENTORIES_DIRECTORY, digest, MAX_INVENTORY_RECORD_BYTES)?;
        let executable = if matches!(kind.as_str(), "cargo" | "rustc") {
            let (inventory, _) = RustToolchainInventory::read(&bytes)?;
            if verified.insert(digest.clone()) {
                verify_files(trust, digest, &tool.root, &inventory.files)?;
            }
            if kind == "cargo" {
                inventory.cargo
            } else {
                inventory.rustc
            }
        } else {
            let (inventory, _) = NativeToolInventory::read(&bytes)?;
            if inventory.key != *kind {
                return Err(substituted(format!(
                    "inventory for {kind} names tool {}",
                    inventory.key
                )));
            }
            if verified.insert(digest.clone()) {
                verify_files(trust, digest, &tool.root, &inventory.files)?;
            }
            inventory.entry
        };
        executables.insert(kind.clone(), Path::new(&tool.root).join(executable));
    }
    let sysroot = &tools.sysroot;
    let bytes = trust.addressed(
        INVENTORIES_DIRECTORY,
        &sysroot.inventory,
        MAX_INVENTORY_RECORD_BYTES,
    )?;
    let (data, _) = ToolDataInventory::read(&bytes)?;
    verify_files(trust, &sysroot.inventory, &sysroot.root, &data.files)?;
    Ok(ToolSet {
        executables,
        sysroot: PathBuf::from(&sysroot.root),
    })
}

use super::trust_root::INVENTORIES_DIRECTORY;
