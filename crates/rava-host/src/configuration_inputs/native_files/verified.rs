//! Verified native file observations kept between builds. A record holds, per inventory, the identity of every
//! file whose bytes were last hashed and matched the inventory, so a later
//! observation that finds the same identity need not read the file again.
//! Records are a per-user cache: one that is missing, malformed, foreign or
//! too large is ignored, which means the files are hashed.
use super::FileIdentity;
use rava_source::configuration::{
    MACOS_CACHE_DIRECTORY as CACHE_DIRECTORY, MACOS_CACHE_PREFIX as CACHE_PREFIX,
};
use rava_source::package_identity::Digest;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const SCHEMA: &str = "rava.native-observations";
const VERSION: u32 = 1;
/// A record larger than this is ignored and never written.
pub(super) const MAX_RECORD_BYTES: u64 = 4 * 1024 * 1024;
/// The bytes of a dyld shared cache file that hold its magic and UUID.
pub(super) const CACHE_HEADER_BYTES: usize = 104;
const CACHE_MAGIC: &[u8; 16] = b"dyld_v1  arm64e\0";

/// The identity of a dyld shared cache file beyond its bytes' digest.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct SharedCache {
    /// The UUID in the file's header, as 32 lower-case hexadecimal digits.
    pub uuid: String,
    /// `kern.osversion` when the file was hashed.
    pub os_build: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct VerifiedFile {
    pub path: String,
    pub digest: String,
    pub device: u64,
    pub inode: u64,
    pub length: u64,
    pub mode: u32,
    pub links: u64,
    pub modified: i64,
    pub modified_nanoseconds: i64,
    pub changed: i64,
    pub changed_nanoseconds: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_cache: Option<SharedCache>,
}
impl VerifiedFile {
    pub fn new(
        path: &str,
        digest: &Digest,
        identity: FileIdentity,
        shared_cache: Option<SharedCache>,
    ) -> Self {
        Self {
            path: path.to_owned(),
            digest: digest.as_str().to_owned(),
            device: identity.device,
            inode: identity.inode,
            length: identity.length,
            mode: identity.mode,
            links: identity.links,
            modified: identity.modified.0,
            modified_nanoseconds: identity.modified.1,
            changed: identity.changed.0,
            changed_nanoseconds: identity.changed.1,
            shared_cache,
        }
    }
    pub fn identity(&self) -> FileIdentity {
        FileIdentity {
            device: self.device,
            inode: self.inode,
            length: self.length,
            mode: self.mode,
            links: self.links,
            modified: (self.modified, self.modified_nanoseconds),
            changed: (self.changed, self.changed_nanoseconds),
        }
    }
}

/// The verified files of one inventory under one canonical root.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct VerifiedRecord {
    pub schema: String,
    pub version: u32,
    pub inventory: String,
    pub root: String,
    pub files: Vec<VerifiedFile>,
}
impl VerifiedRecord {
    pub fn new(inventory: &Digest, root: &Path, mut files: Vec<VerifiedFile>) -> Option<Self> {
        files.sort_by(|left, right| left.path.cmp(&right.path));
        Some(Self {
            schema: SCHEMA.into(),
            version: VERSION,
            inventory: inventory.as_str().to_owned(),
            root: root.to_str()?.to_owned(),
            files,
        })
    }
    /// The verified file at `path`, if this record holds one.
    pub fn file(&self, path: &str) -> Option<&VerifiedFile> {
        self.files
            .binary_search_by(|file| file.path.as_str().cmp(path))
            .ok()
            .map(|index| &self.files[index])
    }
}

/// The per-user directory of verified observation records.
#[derive(Debug)]
pub struct VerifiedCache {
    directory: PathBuf,
}
impl VerifiedCache {
    /// `$HOME/Library/Caches/rava/native-observations` on macOS, and
    /// `$XDG_CACHE_HOME/rava/native-observations` (or `$HOME/.cache/...`)
    /// elsewhere. None when the directory cannot be made private to this user.
    pub fn user() -> Option<Self> {
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        #[cfg(target_os = "macos")]
        let base = home.join("Library/Caches");
        #[cfg(not(target_os = "macos"))]
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".cache"));
        if !base.is_absolute() {
            return None;
        }
        Self::at(base.join("rava").join("native-observations"))
    }
    /// The cache in `directory`, created private to this user if missing.
    pub fn at(directory: PathBuf) -> Option<Self> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&directory)
            .ok()?;
        let metadata = fs::symlink_metadata(&directory).ok()?;
        (metadata.is_dir()
            && metadata.uid() == crate::native_build::identity::effective_uid()
            && metadata.mode() & 0o077 == 0)
            .then_some(Self { directory })
    }
    fn path(&self, inventory: &str) -> PathBuf {
        self.directory.join(format!("{inventory}.json"))
    }
    /// The record of `inventory` under `root`, when one is present, private to
    /// this user and well formed.
    pub(super) fn load(&self, inventory: &Digest, root: &Path) -> Option<VerifiedRecord> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(self.path(inventory.as_str()))
            .ok()?;
        let metadata = file.metadata().ok()?;
        if !metadata.is_file()
            || metadata.uid() != crate::native_build::identity::effective_uid()
            || metadata.mode() & 0o077 != 0
            || metadata.len() > MAX_RECORD_BYTES
        {
            return None;
        }
        let mut bytes = Vec::new();
        file.take(MAX_RECORD_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MAX_RECORD_BYTES {
            return None;
        }
        let record: VerifiedRecord = serde_json::from_slice(&bytes).ok()?;
        (record.schema == SCHEMA
            && record.version == VERSION
            && record.inventory == inventory.as_str()
            && Path::new(&record.root) == root
            && record
                .files
                .windows(2)
                .all(|pair| pair[0].path < pair[1].path))
        .then_some(record)
    }
    /// Replace the record of its inventory. A failed write only means the
    /// files are hashed again next time.
    pub(super) fn store(&self, record: &VerifiedRecord) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let Ok(bytes) = serde_json::to_vec(record) else {
            return;
        };
        if bytes.len() as u64 > MAX_RECORD_BYTES {
            return;
        }
        let temporary = self.directory.join(format!(
            ".{}.{}.{}.tmp",
            record.inventory,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let written = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&temporary)
            .and_then(|mut file| file.write_all(&bytes))
            .and_then(|()| fs::rename(&temporary, self.path(&record.inventory)));
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
    }
}

/// Where dyld shared cache files may be trusted by UUID: the sealed system
/// location under the filesystem root (tests substitute their own root).
#[derive(Clone, Debug)]
pub(super) struct SealedCaches {
    pub root: PathBuf,
    pub os_build: Option<String>,
}
impl SealedCaches {
    pub fn host() -> Self {
        Self {
            root: PathBuf::from("/"),
            os_build: super::super::native_host::os_build(),
        }
    }
    /// Whether `path` under `root` is a dyld shared cache file in the sealed
    /// location, owned by root and writable by nobody else.
    pub fn holds(&self, root: &Path, path: &str, metadata: &fs::Metadata) -> bool {
        root == self.root
            && path
                .strip_prefix(CACHE_DIRECTORY)
                .and_then(|rest| rest.strip_prefix('/'))
                .is_some_and(|name| name.starts_with(CACHE_PREFIX) && !name.contains('/'))
            && metadata.uid() == 0
            && metadata.mode() & 0o022 == 0
    }
}

/// The header UUID of a dyld shared cache file, from its first bytes.
pub(super) fn header_uuid(header: &[u8]) -> Option<String> {
    let header = header.get(..CACHE_HEADER_BYTES)?;
    let uuid = &header[88..104];
    (header[..16] == CACHE_MAGIC[..] && uuid.iter().any(|byte| *byte != 0))
        .then(|| uuid.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Whether a file whose identity changed may keep its verification: it is a
/// sealed dyld shared cache file of the recorded length, the OS build is the
/// one it was hashed under, and its header still carries the recorded UUID.
pub(super) fn same_shared_cache(
    previous: &VerifiedFile,
    length: u64,
    header: &[u8],
    os_build: Option<&str>,
) -> bool {
    previous.length == length
        && previous.shared_cache.as_ref().is_some_and(|recorded| {
            Some(recorded.os_build.as_str()) == os_build
                && header_uuid(header).as_deref() == Some(recorded.uuid.as_str())
        })
}
