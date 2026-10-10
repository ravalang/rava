//! Host tool inventories for native composition (Design 110, decision 1).
//! The four native tools reuse `rava.native-tool-inventory`; the Rust
//! toolchain has its own record because it has two entries, cargo and rustc.
use super::*;
use crate::package_identity::Digest;

pub const RUST_TOOLCHAIN_SCHEMA: &str = "rava.rust-toolchain-inventory";
pub const MAX_INVENTORY_RECORD_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_INVENTORY_FILES: usize = 65_536;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolFile {
    pub path: String,
    pub length: u64,
    pub digest: Digest,
    pub executable: bool,
}

/// Every file of a Rust toolchain that cargo and rustc load: executables,
/// shared libraries and the target's standard library.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RustToolchainInventory {
    pub schema: String,
    pub version: u64,
    pub target: String,
    pub release: String,
    pub cargo: String,
    pub rustc: String,
    pub files: Vec<ToolFile>,
}
impl RustToolchainInventory {
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (record, digest): (Self, Digest) =
            read_record(bytes, MAX_INVENTORY_RECORD_BYTES, RUST_TOOLCHAIN_SCHEMA)?;
        record.check()?;
        Ok((record, digest))
    }
    pub fn encode(&self) -> Result<(Vec<u8>, Digest), NativeError> {
        encode_with_digest(self, MAX_INVENTORY_RECORD_BYTES)
    }
    pub fn check(&self) -> Result<(), NativeError> {
        check_files(&self.files)?;
        for entry in [&self.cargo, &self.rustc] {
            check(
                self.files
                    .iter()
                    .any(|file| &file.path == entry && file.executable),
                || format!("toolchain entry {entry:?} must be an executable inventory file"),
            )?;
        }
        check(
            public_text(&self.release) && !self.release.is_empty(),
            || "toolchain release is invalid".into(),
        )
    }
}

pub const NATIVE_TOOL_SCHEMA: &str = "rava.native-tool-inventory";
pub const TOOL_DATA_SCHEMA: &str = "rava.tool-data-inventory";
pub const SDK_INVENTORY_SCHEMA: &str = "rava.native.sdk-inventory";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryReference {
    pub key: String,
    pub inventory: Digest,
}

/// The catalog's `rava.native-tool-inventory` record, read here for the host's
/// composition tools: `ar`, `cc`, `cxx` and `ranlib`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeToolInventory {
    pub schema: String,
    pub version: u64,
    pub key: String,
    pub target: String,
    pub entry: String,
    pub files: Vec<ToolFile>,
    pub data: Vec<InventoryReference>,
}
impl NativeToolInventory {
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (record, digest): (Self, Digest) =
            read_record(bytes, MAX_INVENTORY_RECORD_BYTES, NATIVE_TOOL_SCHEMA)?;
        check(COMPOSITION_TOOLS.contains(&record.key.as_str()), || {
            format!(
                "native tool inventory key {:?} is not a composition tool",
                record.key
            )
        })?;
        check_files(&record.files)?;
        check(
            record
                .files
                .iter()
                .any(|file| file.path == record.entry && file.executable),
            || "the tool entry must be an executable inventory file".into(),
        )?;
        Ok((record, digest))
    }
}

/// The catalog's `rava.tool-data-inventory` record (a sysroot, for example).
/// Aliases and searches belong to the catalog's link driver; a native build
/// verifies only the files.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolDataInventory {
    pub schema: String,
    pub version: u64,
    pub target: String,
    pub role: String,
    pub files: Vec<ToolFile>,
    pub aliases: serde_json::Value,
    pub searches: serde_json::Value,
}
impl ToolDataInventory {
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (record, digest): (Self, Digest) =
            read_record(bytes, MAX_INVENTORY_RECORD_BYTES, TOOL_DATA_SCHEMA)?;
        check_files(&record.files)?;
        Ok((record, digest))
    }
}

/// The adapter SDK source closure a composition builds from (Design 111,
/// decision 3): the SDK, rava-runtime and their vendored dependencies, with
/// the paired compiler's identity inputs. Its digest is a native
/// configuration's `native_sdk`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SdkInventory {
    pub schema: String,
    pub version: u64,
    pub contract: u64,
    pub target: String,
    pub files: Vec<ToolFile>,
}
impl SdkInventory {
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (record, digest): (Self, Digest) =
            read_record(bytes, MAX_INVENTORY_RECORD_BYTES, SDK_INVENTORY_SCHEMA)?;
        check(record.contract == 1, || {
            "this toolchain composes SDK contract 1".into()
        })?;
        check_files(&record.files)?;
        Ok((record, digest))
    }
}

fn check_files(files: &[ToolFile]) -> Result<(), NativeError> {
    check(
        !files.is_empty()
            && files.len() <= MAX_INVENTORY_FILES
            && files.windows(2).all(|pair| pair[0].path < pair[1].path),
        || "inventory files must be sorted by path, unique and at most 65,536".into(),
    )?;
    check(files.iter().all(|file| relative_path(&file.path)), || {
        "inventory file paths must be contained relative paths".into()
    })
}
