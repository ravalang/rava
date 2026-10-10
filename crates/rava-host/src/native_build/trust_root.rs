//! The host trust root. The directory named by `--native-policy FILE`'s parent is canonicalized once,
//! then every component is opened without following links. The root and every
//! record must belong to the invoking user (or root) and must not be writable
//! by group or others.
use super::host_failure;
use crate::source_files::native::Directory;
use rava_source::{native::*, package_identity::Digest};
use std::{
    ffi::OsStr,
    fs::{File, Metadata},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

pub const POLICY_FILE: &str = "policy.json";
pub const HOST_TOOLS_FILE: &str = "native-tools.json";
pub const INVENTORIES_DIRECTORY: &str = "inventories";
pub const ADMISSIONS_DIRECTORY: &str = "admissions";

fn refuse(detail: impl Into<String>) -> NativeError {
    NativeError::new(NativeReason::NotAuthorized, detail)
}
fn integrity(detail: impl Into<String>) -> NativeError {
    NativeError::new(NativeReason::Integrity, detail)
}

/// The invoking user's effective uid.
pub fn effective_uid() -> u32 {
    super::identity::effective_uid()
}

/// Owned by the invoking user or root, and not writable by group or others.
fn owned_safely(metadata: &Metadata, what: &str) -> Result<(), NativeError> {
    let uid = effective_uid();
    if metadata.uid() != uid && metadata.uid() != 0 {
        return Err(refuse(format!("{what} belongs to another user")));
    }
    if metadata.mode() & 0o022 != 0 {
        return Err(refuse(format!("{what} is writable by group or others")));
    }
    Ok(())
}

/// The pinned root directory and its record readers.
pub struct RootDirectory {
    path: PathBuf,
    directory: Directory,
}

pub struct TrustRoot {
    root: RootDirectory,
    pub policy: Policy,
    pub policy_digest: Digest,
    pub host_tools: Option<HostTools>,
}

impl std::ops::Deref for TrustRoot {
    type Target = RootDirectory;
    fn deref(&self) -> &RootDirectory {
        &self.root
    }
}

impl TrustRoot {
    /// Open the trust root that holds `policy_file`. The file must be named
    /// `policy.json`; its parent is the root.
    pub fn open(policy_file: &Path) -> Result<Self, NativeError> {
        if policy_file.file_name() != Some(OsStr::new(POLICY_FILE)) {
            return Err(refuse("--native-policy names the trust root's policy.json"));
        }
        let parent = policy_file
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        // The host's one deliberate canonicalization of the selected root.
        let path = std::fs::canonicalize(parent)
            .map_err(|error| refuse(format!("cannot open the trust root: {error}")))?;
        let directory = Directory::open_absolute(&path)
            .map_err(|error| refuse(format!("cannot open the trust root: {error}")))?;
        let metadata = directory
            .metadata()
            .map_err(|error| refuse(format!("cannot inspect the trust root: {error}")))?;
        owned_safely(&metadata, "the trust root")?;
        let root = RootDirectory { path, directory };
        let (policy, policy_digest) =
            Policy::read(&root.read(POLICY_FILE, MAX_TRUST_RECORD_BYTES)?)?;
        let host_tools = match root.read_optional(HOST_TOOLS_FILE, MAX_TRUST_RECORD_BYTES)? {
            Some(bytes) => Some(HostTools::read(&bytes)?.0),
            None => None,
        };
        Ok(Self {
            root,
            policy,
            policy_digest,
            host_tools,
        })
    }

    /// The host's composition tools; a native context needs them.
    pub fn host_tools(&self) -> Result<&HostTools, NativeError> {
        self.host_tools.as_ref().ok_or_else(|| {
            NativeError::new(
                NativeReason::UnsupportedContext,
                "the trust root has no native-tools.json; native composition is unavailable",
            )
        })
    }
}

impl RootDirectory {
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn open_checked(&self, relative: &str) -> Result<Option<File>, NativeError> {
        match self.directory.open_regular(Path::new(relative)) {
            Ok(file) => {
                let metadata = file
                    .metadata()
                    .map_err(|error| refuse(format!("cannot inspect {relative}: {error}")))?;
                owned_safely(&metadata, relative)?;
                Ok(Some(file))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(refuse(format!("cannot open {relative}: {error}"))),
        }
    }

    fn read_file(file: File, relative: &str, maximum: usize) -> Result<Vec<u8>, NativeError> {
        let mut bytes = Vec::new();
        file.take(maximum as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| host_failure(format!("cannot read {relative}: {error}")))?;
        if bytes.len() > maximum {
            return Err(NativeError::new(
                NativeReason::BuildLimit,
                format!("{relative} exceeds {maximum} bytes"),
            ));
        }
        Ok(bytes)
    }

    /// Read one record that must exist.
    pub fn read(&self, relative: &str, maximum: usize) -> Result<Vec<u8>, NativeError> {
        self.read_optional(relative, maximum)?
            .ok_or_else(|| refuse(format!("the trust root has no {relative}")))
    }

    pub fn read_optional(
        &self,
        relative: &str,
        maximum: usize,
    ) -> Result<Option<Vec<u8>>, NativeError> {
        match self.open_checked(relative)? {
            Some(file) => Ok(Some(Self::read_file(file, relative, maximum)?)),
            None => Ok(None),
        }
    }

    /// A content-addressed record: `<directory>/<digest>.json` whose bytes
    /// hash to that digest.
    pub fn addressed(
        &self,
        directory: &str,
        digest: &Digest,
        maximum: usize,
    ) -> Result<Vec<u8>, NativeError> {
        let relative = format!("{directory}/{}.json", digest.as_str());
        let bytes = self.read(&relative, maximum)?;
        if &digest_bytes(&bytes) != digest {
            return Err(integrity(format!("{relative} does not hash to its name")));
        }
        Ok(bytes)
    }

    /// Replace one owner-only bookkeeping file atomically (write, sync, rename).
    pub fn replace(&self, directory: &str, name: &str, bytes: &[u8]) -> Result<(), NativeError> {
        let temporary = format!(".{name}.{}.tmp", std::process::id());
        let _ = std::fs::remove_file(self.path.join(directory).join(&temporary));
        self.create(directory, &temporary, bytes)?;
        let folder = self.path.join(directory);
        std::fs::rename(folder.join(&temporary), folder.join(name))
            .and_then(|()| File::open(&folder)?.sync_all())
            .map_err(|error| {
                NativeError::new(
                    NativeReason::PublicationFailed,
                    format!("cannot replace {directory}/{name}: {error}"),
                )
            })
    }

    /// Create one new owner-only file in a subdirectory and make it durable.
    pub fn create(&self, directory: &str, name: &str, bytes: &[u8]) -> Result<(), NativeError> {
        let folder = self.path.join(directory);
        match std::fs::create_dir(&folder) {
            Ok(()) => {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).map_err(
                    |error| NativeError::new(NativeReason::PublicationFailed, error.to_string()),
                )?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(NativeError::new(
                    NativeReason::PublicationFailed,
                    format!("cannot create {directory}/: {error}"),
                ));
            }
        }
        let path = folder.join(name);
        let publish = || -> std::io::Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(&path)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            File::open(&folder)?.sync_all()
        };
        publish().map_err(|error| {
            NativeError::new(
                NativeReason::PublicationFailed,
                format!("cannot write {directory}/{name}: {error}"),
            )
        })
    }
}
