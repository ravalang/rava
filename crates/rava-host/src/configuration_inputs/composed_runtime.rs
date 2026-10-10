//! A composed runtime archive (Design 111, implementation notes). A configured
//! native build of a program with adapters links it in place of the catalog
//! runtime once its length and SHA-256 match the composition's BuildRecord,
//! and refuses to publish if it changed by the end of the link.
use super::{LoadError, io_error};
use crate::source_files::native::Directory;
use rava_source::package_identity::Digest;
use sha2::{Digest as _, Sha256};
use std::{
    fs::{File, Metadata},
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

/// The archive a composition build published, with its recorded identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComposedRuntime {
    /// An absolute path below the composition's output root.
    pub path: PathBuf,
    pub length: u64,
    pub digest: Digest,
}

type Identity = (u64, u64, u64, i64, i64, i64, i64);

fn identity(metadata: &Metadata) -> Identity {
    (
        metadata.dev(),
        metadata.ino(),
        metadata.len(),
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.ctime(),
        metadata.ctime_nsec(),
    )
}

/// The opened, checked archive, held until the link has finished.
#[derive(Debug)]
pub struct ObservedRuntime<'a> {
    runtime: &'a ComposedRuntime,
    file: File,
    identity: Identity,
}

impl ComposedRuntime {
    /// Open the archive without following links and check its bytes.
    pub fn observe(&self) -> Result<ObservedRuntime<'_>, LoadError> {
        let parent = self
            .path
            .parent()
            .filter(|_| self.path.is_absolute())
            .ok_or(LoadError::Invalid(
                "the composed runtime needs an absolute path",
            ))?;
        let name = self.path.file_name().ok_or(LoadError::Invalid(
            "the composed runtime path has no file name",
        ))?;
        let directory = Directory::open_absolute(parent).map_err(io_error)?;
        let mut file = directory.open_regular(Path::new(name)).map_err(io_error)?;
        let before = file.metadata().map_err(io_error)?;
        if !before.is_file() || before.len() != self.length {
            return Err(LoadError::Changed);
        }
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 64 * 1024];
        let mut read = 0u64;
        loop {
            let count = file.read(&mut buffer).map_err(io_error)?;
            if count == 0 {
                break;
            }
            read += count as u64;
            if read > self.length {
                return Err(LoadError::Changed);
            }
            hasher.update(&buffer[..count]);
        }
        let hex: String = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if read != self.length || hex != self.digest.as_str() {
            return Err(LoadError::Changed);
        }
        let observed = ObservedRuntime {
            runtime: self,
            identity: identity(&before),
            file,
        };
        observed.revalidate()?;
        Ok(observed)
    }
}

impl ObservedRuntime<'_> {
    /// The opened file and the path still name the same unchanged file.
    pub fn revalidate(&self) -> Result<(), LoadError> {
        let opened = identity(&self.file.metadata().map_err(io_error)?);
        let current = identity(&std::fs::symlink_metadata(&self.runtime.path).map_err(io_error)?);
        if opened != self.identity || current != self.identity {
            return Err(LoadError::Changed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(bytes: &[u8]) -> Digest {
        let hex: String = Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Digest::parse(&hex).unwrap()
    }

    #[test]
    fn a_composed_runtime_must_match_its_record_and_stay_unchanged() {
        let directory = std::env::temp_dir().join(format!("rava-composed-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let directory = std::fs::canonicalize(&directory).unwrap();
        let path = directory.join("librava_composed_runtime.a");
        std::fs::write(&path, b"!<arch>\nexample").unwrap();
        let runtime = ComposedRuntime {
            path: path.clone(),
            length: 15,
            digest: digest(b"!<arch>\nexample"),
        };
        let observed = runtime.observe().unwrap();
        observed.revalidate().unwrap();
        drop(observed);
        // Another length or digest is refused before the link.
        let longer = ComposedRuntime {
            length: 16,
            ..runtime.clone()
        };
        assert!(matches!(longer.observe(), Err(LoadError::Changed)));
        let other = ComposedRuntime {
            digest: digest(b"other"),
            ..runtime.clone()
        };
        assert!(matches!(other.observe(), Err(LoadError::Changed)));
        // A replaced file is noticed after the link.
        let observed = runtime.observe().unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"!<arch>\nexample").unwrap();
        assert!(observed.revalidate().is_err());
        drop(observed);
        // A link in place of the archive is refused.
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(directory.join("elsewhere"), &path).unwrap();
        assert!(runtime.observe().is_err());
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
