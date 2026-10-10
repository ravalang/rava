use super::{
    errors,
    metadata::{Budget, MAX_PATH, MAXIMUM},
};
use crate::{BuildError, Reporting, TemporaryDirectory, failure};
use rava_host::source_files::{build_paths, build_publication::PinnedPublication};
use std::{
    fmt::{self, Write as _},
    fs::{self, File, Metadata},
    io::{self, Write as _},
    mem::size_of,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

// Rust 1.96 Unix std's path adapter uses CString::new(&[u8]), whose specialized
// constructor reserves len + 1 once. Hard-link publication holds at most two
// such C strings. Four path capacities cover both owners and conversion overlap;
// the remaining allowance covers fixed name/descriptor/metadata scratch.
const IO_SCRATCH: usize =
    4 * (MAX_PATH + 1) + 3 * size_of::<File>() + 3 * size_of::<Metadata>() + 512;

pub(super) struct Staging {
    directory: TemporaryDirectory,
    output: PathBuf,
    publication: Option<PinnedPublication>,
}
impl Staging {
    pub(super) fn create(
        output: &Path,
        reporting: Reporting,
        retained: usize,
    ) -> Result<Self, BuildError> {
        let mut budget = Budget::new(retained)?;
        budget.reserve(size_of::<Self>() + IO_SCRATCH)?;
        let output = if output.is_absolute() {
            budget.copy_path(output)?
        } else {
            let cwd = build_paths::current_directory(budget.remaining())
                .map_err(|error| errors::path("resolve the output directory", error))?;
            let cwd_bytes = size_of::<PathBuf>() + cwd.capacity();
            budget.reserve(cwd_bytes)?;
            let output = budget.join_path(&cwd, Some(output))?;
            drop(cwd);
            budget.release(cwd_bytes);
            output
        };
        if output.file_name().is_none() {
            return Err(failure::output(
                "publish executable",
                &output,
                "The output path needs a file name.",
                "Supply an executable file path inside an existing directory.",
            ));
        }
        match fs::symlink_metadata(&output) {
            Ok(_) => {
                return Err(failure::output(
                    "publish executable",
                    &output,
                    "An output already exists at the requested path.",
                    "Choose another output path; publishing preserves existing files.",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(failure::io(
                    "E_OUTPUT",
                    "inspect the output path",
                    &output,
                    error,
                ));
            }
        }
        let parent = output.parent().expect("absolute output with a filename");
        let mut directory = create_directory(parent, reporting, &mut budget)?;
        let canonical = build_paths::canonical_directory(directory.path(), budget.remaining())
            .map_err(|error| errors::path("resolve the private build directory", error))?;
        budget.reserve(size_of::<PathBuf>() + canonical.capacity())?;
        let original = std::mem::replace(&mut directory.path, canonical);
        let released = size_of::<PathBuf>() + original.capacity();
        drop(original);
        budget.release(released);
        let publication = match PinnedPublication::capture(
            directory.path(),
            output.file_name().expect("checked output name"),
            budget.remaining(),
        ) {
            Ok(publication) => publication,
            Err(error) => {
                directory.retain_after_identity_failure(io::Error::other(format!(
                    "The build directory was retained because its publication identity could not be established: {error}"
                )));
                return Err(errors::publication(&output, error));
            }
        };
        // Self already includes the optional guard's inline header. Its receipt
        // additionally owns names and fixed revalidation/publication scratch.
        budget.reserve(publication.metadata_bytes() - size_of::<PinnedPublication>())?;
        let result = Self {
            directory,
            output,
            publication: Some(publication),
        };
        for name in ["home", "temporary", "tools"] {
            let path = budget.temporary_path(result.directory.path(), Path::new(name))?;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .map_err(|error| {
                    failure::io(
                        "E_OUTPUT",
                        "create a private build directory for",
                        &result.output,
                        error,
                    )
                })?;
            let released = size_of::<PathBuf>() + path.capacity();
            drop(path);
            budget.release(released);
        }
        budget.release(IO_SCRATCH);
        debug_assert_eq!(budget.used() - retained, result.metadata_bytes());
        Ok(result)
    }
    pub(super) fn path(&self) -> &PathBuf {
        &self.directory.path
    }
    pub(super) fn output(&self) -> &Path {
        &self.output
    }
    pub(super) fn metadata_bytes(&self) -> usize {
        size_of::<Self>()
            + self.directory.path.capacity()
            + self.output.capacity()
            + self.publication.as_ref().map_or(0, |value| {
                value.metadata_bytes() - size_of::<PinnedPublication>()
            })
    }
    /// BoundNativePlan's receipt owns the borrowed staging path header/capacity.
    pub(super) fn metadata_without_plan_path(&self) -> usize {
        self.metadata_bytes() - size_of::<PathBuf>() - self.directory.path.capacity()
    }
    pub(super) fn write_ir(&self, ir: &str, remaining: usize) -> Result<(), BuildError> {
        let mut budget = scratch(remaining)?;
        let path = budget.temporary_path(self.path(), Path::new("module.ll"))?;
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|error| {
                failure::io(
                    "E_OUTPUT",
                    "reserve generated native code for",
                    self.output(),
                    error,
                )
            })?;
        file.write_all(ir.as_bytes()).map_err(|error| {
            failure::io(
                "E_OUTPUT",
                "write generated native code for",
                self.output(),
                error,
            )
        })
    }
    pub(super) fn placeholder(
        &self,
        path: &Path,
        remaining: usize,
    ) -> Result<Placeholder, BuildError> {
        scratch(remaining)?.check(size_of::<Placeholder>())?;
        let file = File::options()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|error| {
                failure::io(
                    "E_OUTPUT",
                    "reserve the native object placeholder for",
                    self.output(),
                    error,
                )
            })?;
        let meta = file.metadata().map_err(|error| {
            failure::io(
                "E_OUTPUT",
                "inspect the native object placeholder for",
                self.output(),
                error,
            )
        })?;
        Ok(Placeholder {
            file,
            identity: identity(&meta),
        })
    }
    pub(super) fn regular_output(
        &self,
        path: &Path,
        executable: bool,
        remaining: usize,
    ) -> Result<(), BuildError> {
        scratch(remaining)?;
        let metadata = fs::symlink_metadata(path).map_err(|error| {
            failure::io(
                "E_OUTPUT",
                "inspect native build output for",
                self.output(),
                error,
            )
        })?;
        if !metadata.is_file() || (executable && metadata.mode() & 0o111 == 0) {
            return Err(failure::output(
                "inspect native build output",
                self.output(),
                if executable {
                    "The selected linker must produce a regular executable."
                } else {
                    "The selected compiler must produce a regular object file."
                },
                "Check the selected native toolchain and its recorded build plan.",
            ));
        }
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn publish(&self, executable: &Path, _remaining: usize) -> Result<(), BuildError> {
        self.publish_opened(executable).map(drop)
    }
    pub(super) fn publish_opened(&self, executable: &Path) -> Result<File, BuildError> {
        if executable.parent() != Some(self.path().as_path()) {
            return Err(failure::output(
                "inspect native publication source",
                self.output(),
                "The executable must belong to this build's pinned stage.",
                "Keep this program and report the native build failure to the Rava project.",
            ));
        }
        self.publication
            .as_ref()
            .expect("configured publication guard")
            .publish_opened(
                self.path(),
                executable.file_name().expect("checked executable parent"),
            )
            .map_err(|error| errors::publication(self.output(), error))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if let Some(publication) = &self.publication
            && let Err(error) = publication.revalidate(self.directory.path())
        {
            self.directory.retain_after_identity_failure(io::Error::other(format!(
                "The owned build directory was retained because its pathname identity changed: {error}"
            )));
        }
    }
}

pub(super) struct Placeholder {
    file: File,
    identity: (u64, u64),
}
impl Placeholder {
    pub(super) fn metadata_bytes(&self) -> usize {
        size_of::<Self>()
    }
    pub(super) fn remove(
        &self,
        path: &Path,
        output: &Path,
        remaining: usize,
    ) -> Result<(), BuildError> {
        scratch(remaining)?;
        let pinned = self.file.metadata().map_err(|error| {
            failure::io(
                "E_OUTPUT",
                "inspect the native object placeholder for",
                output,
                error,
            )
        })?;
        let current = fs::symlink_metadata(path).map_err(|error| {
            failure::io(
                "E_OUTPUT",
                "recheck the native object placeholder for",
                output,
                error,
            )
        })?;
        if !current.is_file()
            || current.len() != 0
            || current.nlink() != 1
            || identity(&current) != self.identity
            || identity(&pinned) != self.identity
            || pinned.len() != 0
        {
            return Err(failure::output(
                "remove native object placeholder",
                output,
                "The private native object placeholder changed during preparation.",
                "Retry the build with an unchanged private staging directory.",
            ));
        }
        fs::remove_file(path).map_err(|error| {
            failure::io(
                "E_OUTPUT",
                "remove the native object placeholder for",
                output,
                error,
            )
        })
    }
}
fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}
fn scratch(remaining: usize) -> Result<Budget, BuildError> {
    let mut budget = Budget::new(MAXIMUM.saturating_sub(remaining.min(MAXIMUM)))?;
    budget.reserve(IO_SCRATCH)?;
    Ok(budget)
}

struct Name {
    bytes: [u8; 96],
    length: usize,
}
impl fmt::Write for Name {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        let end = self.length.checked_add(value.len()).ok_or(fmt::Error)?;
        let destination = self.bytes.get_mut(self.length..end).ok_or(fmt::Error)?;
        destination.copy_from_slice(value.as_bytes());
        self.length = end;
        Ok(())
    }
}
fn create_directory(
    parent: &Path,
    reporting: Reporting,
    budget: &mut Budget,
) -> Result<TemporaryDirectory, BuildError> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| {
            failure::io(
                "E_OUTPUT",
                "choose a temporary directory name for",
                parent,
                error,
            )
        })?
        .as_nanos();
    for attempt in 0..100 {
        let mut name = Name {
            bytes: [0; 96],
            length: 0,
        };
        write!(name, ".rava-build-{}-{stamp}-{attempt}", std::process::id())
            .expect("the fixed native build name fits 96 bytes");
        let name = std::str::from_utf8(&name.bytes[..name.length]).expect("ASCII build name");
        let path = budget.join_path(parent, Some(Path::new(name)))?;
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => {
                return Ok(TemporaryDirectory {
                    path,
                    reporting,
                    cleanup: true,
                });
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let capacity = path.capacity();
                drop(path);
                budget.release(capacity);
            }
            Err(error) => {
                return Err(failure::io(
                    "E_OUTPUT",
                    "create a temporary build directory in",
                    parent,
                    error,
                ));
            }
        }
    }
    Err(failure::output(
        "create temporary build directory",
        parent,
        "All 100 temporary build directory names were already in use.",
        "Choose another build directory or inspect stale .rava-build directories.",
    ))
}
