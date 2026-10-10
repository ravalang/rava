//! Private immutable inputs, pinned beneath one selected host cache root.
//! See P03-E-OBJECT-STORE for the filesystem and lifetime contract.
use super::*;
use sha2::{Digest as _, Sha256};
use std::{
    os::unix::fs::FileExt,
    sync::atomic::{AtomicU64, Ordering},
};
mod os;
#[cfg(test)]
mod tests;

const GUARD: &CStr = c".rava.cache.guard";
const SCRATCH: usize = 64 * 1024;
const MAX_PATH: usize = 16_384;

#[derive(Clone, Copy, Debug)]
pub enum ObjectClass {
    Object,
    Index,
}
#[derive(Debug)]
pub enum StoreFailure {
    Missing,
    Invalid,
    Changed,
    Integrity,
    Limit,
    Io(io::Error),
}
#[derive(Debug)]
pub struct StoreError {
    pub failure: StoreFailure,
    pub stage: &'static str,
    pub published: bool,
    pub cleanup: Option<String>,
}
type Result<T> = std::result::Result<T, StoreError>;
fn fail(stage: &'static str, failure: StoreFailure) -> StoreError {
    StoreError {
        failure,
        stage,
        published: false,
        cleanup: None,
    }
}
fn host(stage: &'static str, error: io::Error) -> StoreError {
    fail(
        stage,
        if error.kind() == io::ErrorKind::NotFound {
            StoreFailure::Missing
        } else {
            StoreFailure::Io(error)
        },
    )
}
fn secure(file: &File, directory: bool) -> Result<Metadata> {
    let stage = "inspect private input storage";
    let metadata = file.metadata().map_err(|e| host(stage, e))?;
    if metadata.uid() != os::user()
        || metadata.mode() & 0o077 != 0
        || if directory {
            !metadata.is_dir()
        } else {
            !metadata.is_file() || metadata.nlink() != 1 || metadata.mode() & 0o111 != 0
        }
        || !os::empty_acl(file).map_err(|e| host(stage, e))?
    {
        return Err(fail(stage, StoreFailure::Invalid));
    }
    Ok(metadata)
}
fn digest_matches(bytes: &[u8], expected: &str) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    expected.len() == 64
        && digest.iter().enumerate().all(|(i, b)| {
            expected.as_bytes()[2 * i] == HEX[(b >> 4) as usize]
                && expected.as_bytes()[2 * i + 1] == HEX[(b & 15) as usize]
        })
}
fn name(class: ObjectClass, digest: &str) -> Result<CString> {
    if !rava_source::identity::valid_digest(digest) {
        return Err(fail("select immutable input", StoreFailure::Invalid));
    }
    let mut bytes = [0u8; 70];
    bytes[..64].copy_from_slice(digest.as_bytes());
    let length = match class {
        ObjectClass::Object => 64,
        ObjectClass::Index => {
            bytes[64..69].copy_from_slice(b".json");
            69
        }
    };
    cstr(&bytes[..length]).map_err(|e| host("select immutable input", e))
}
fn open_optional(dir: &File, name: &CStr) -> Result<Option<File>> {
    match open_at(dir, name, libc::O_RDONLY) {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(host("open immutable input", error)),
    }
}
fn check_entry(dir: &File, name: &CStr, file: &File, directory: bool) -> Result<()> {
    let current = open_at(
        dir,
        name,
        libc::O_RDONLY | if directory { libc::O_DIRECTORY } else { 0 },
    )
    .map_err(|e| host("recheck immutable input identity", e))?;
    if identity(&secure(&current, directory)?) != identity(&secure(file, directory)?) {
        return Err(fail(
            "recheck immutable input identity",
            StoreFailure::Changed,
        ));
    }
    Ok(())
}
struct Guard {
    file: LockedFile,
}
impl Guard {
    fn acquire(root: &File, write: bool) -> Result<Self> {
        let file = open_at(root, GUARD, libc::O_RDWR | libc::O_CREAT)
            .map_err(|e| host("open input cache guard", e))?;
        secure(&file, false)?;
        let file = if write {
            LockedFile::exclusive(file)
        } else {
            LockedFile::shared(file)
        }
        .map_err(|e| host("reserve input cache", e.into()))?;
        let result = Self { file };
        result.check(root)?;
        Ok(result)
    }
    fn check(&self, root: &File) -> Result<()> {
        check_entry(root, GUARD, &self.file, false)
    }
}

pub struct InputStore {
    path: PathBuf,
    root: File,
    objects: File,
    hashes: File,
    indexes: File,
}
/// Returned bytes remain immutable while this handle holds shared object ownership.
pub struct PinnedInput {
    _file: LockedFile,
    bytes: Vec<u8>,
}
/// Shared object ownership retained after copying verified bytes into a snapshot.
pub struct InputPin {
    _file: LockedFile,
}
impl PinnedInput {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn capacity(&self) -> usize {
        self.bytes.capacity()
    }
    pub fn into_pin(self) -> InputPin {
        let Self { _file, bytes } = self;
        drop(bytes);
        InputPin { _file }
    }
}
fn directory(parent: &File, name: &CStr) -> Result<File> {
    match os::mkdir(parent, name) {
        Ok(()) => parent
            .sync_all()
            .map_err(|e| host("sync input directory", e))?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(host("create private input directory", error)),
    }
    let file = open_at(parent, name, libc::O_RDONLY | libc::O_DIRECTORY)
        .map_err(|e| host("open private input directory", e))?;
    secure(&file, true)?;
    Ok(file)
}
fn root_directory(path: &Path) -> Result<File> {
    let raw = path.as_os_str().as_bytes();
    if !raw.starts_with(b"/") || raw.len() > MAX_PATH {
        return Err(fail("open input cache root", StoreFailure::Invalid));
    }
    let mut directory = SourceDirectory::open(Path::new("/"))
        .map_err(|error| host("open filesystem root", error))?
        .directory;
    for part in raw[1..].split(|byte| *byte == b'/') {
        if matches!(part, b"" | b"." | b"..") || part.len() > 255 {
            return Err(fail("open input cache root", StoreFailure::Invalid));
        }
        let part = cstr(part).map_err(|error| host("open input cache root", error))?;
        directory = open_at(&directory, &part, libc::O_RDONLY | libc::O_DIRECTORY)
            .map_err(|error| host("open input cache root", error))?;
    }
    Ok(directory)
}
impl InputStore {
    /// Complete bounded opening allowance, including path/component controls.
    pub fn opening_metadata_bytes(path: &Path) -> usize {
        std::mem::size_of::<Self>() + path.as_os_str().as_bytes().len() + MAX_PATH + SCRATCH + 1024
    }
    /// Retained state and fixed publication scratch, for a caller's shared budget.
    pub fn publication_metadata_bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.path.capacity() + SCRATCH + 1024
    }
    pub fn open(path: &Path) -> Result<Self> {
        let length = path.as_os_str().as_bytes().len();
        if !path.is_absolute() || length > MAX_PATH {
            return Err(fail("select input cache root", StoreFailure::Invalid));
        }
        let mut owned = PathBuf::new();
        owned
            .try_reserve_exact(length)
            .map_err(|_| fail("select input cache root", StoreFailure::Limit))?;
        if owned.capacity() > MAX_PATH {
            return Err(fail("select input cache root", StoreFailure::Limit));
        }
        owned.push(path);
        let root = root_directory(path)?;
        secure(&root, true)?;
        let guard = Guard::acquire(&root, true)?;
        let objects = directory(&root, c"objects")?;
        let hashes = directory(&objects, c"sha256")?;
        let indexes = directory(&root, c"indexes")?;
        let result = Self {
            path: owned,
            root,
            objects,
            hashes,
            indexes,
        };
        result.check(&guard)?;
        Ok(result)
    }
    fn check(&self, guard: &Guard) -> Result<()> {
        let root = root_directory(&self.path)?;
        if identity(&secure(&root, true)?) != identity(&secure(&self.root, true)?) {
            return Err(fail("recheck input cache root", StoreFailure::Changed));
        }
        guard.check(&self.root)?;
        check_entry(&self.root, c"objects", &self.objects, true)?;
        check_entry(&self.objects, c"sha256", &self.hashes, true)?;
        check_entry(&self.root, c"indexes", &self.indexes, true)
    }
    fn directory(&self, class: ObjectClass) -> &File {
        match class {
            ObjectClass::Object => &self.hashes,
            ObjectClass::Index => &self.indexes,
        }
    }
    pub fn read(
        &self,
        class: ObjectClass,
        digest: &str,
        length: usize,
        maximum: usize,
    ) -> Result<PinnedInput> {
        self.read_input(class, digest, Some(length), maximum)
    }
    pub fn read_bounded(
        &self,
        class: ObjectClass,
        digest: &str,
        maximum: usize,
    ) -> Result<PinnedInput> {
        self.read_input(class, digest, None, maximum)
    }
    fn read_input(
        &self,
        class: ObjectClass,
        digest: &str,
        expected: Option<usize>,
        maximum: usize,
    ) -> Result<PinnedInput> {
        let name = name(class, digest)?;
        if expected.is_some_and(|length| length > maximum) {
            return Err(fail("admit immutable input bytes", StoreFailure::Limit));
        }
        let guard = Guard::acquire(&self.root, false)?;
        self.check(&guard)?;
        let directory = self.directory(class);
        let file = open_optional(directory, &name)?
            .ok_or_else(|| fail("open immutable input", StoreFailure::Missing))?;
        let file = LockedFile::shared(file).map_err(|e| host("pin immutable input", e.into()))?;
        let before = secure(&file, false)?;
        if expected.is_some_and(|length| before.len() != length as u64) {
            return Err(fail(
                "verify immutable input length",
                StoreFailure::Integrity,
            ));
        }
        let length = usize::try_from(before.len())
            .ok()
            .filter(|length| *length <= maximum)
            .ok_or_else(|| fail("admit immutable input bytes", StoreFailure::Limit))?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(length)
            .map_err(|_| fail("admit immutable input bytes", StoreFailure::Limit))?;
        if bytes.capacity() > maximum {
            return Err(fail("admit immutable input bytes", StoreFailure::Limit));
        }
        bytes.resize(length, 0);
        file.read_exact_at(&mut bytes, 0)
            .map_err(|e| host("read immutable input", e))?;
        let mut extra = [0];
        if file
            .read_at(&mut extra, length as u64)
            .map_err(|e| host("read immutable input end", e))?
            != 0
            || !digest_matches(&bytes, digest)
        {
            return Err(fail(
                "verify immutable input bytes",
                StoreFailure::Integrity,
            ));
        }
        if revision(&before) != revision(&secure(&file, false)?) {
            return Err(fail("recheck immutable input", StoreFailure::Changed));
        }
        check_entry(directory, &name, &file, false)?;
        self.check(&guard)?;
        Ok(PinnedInput { _file: file, bytes })
    }
    /// Returns true for a newly published object and false for verified reuse.
    pub fn put(
        &self,
        class: ObjectClass,
        digest: &str,
        bytes: &[u8],
        maximum: usize,
    ) -> Result<bool> {
        self.put_with(
            class,
            digest,
            bytes,
            maximum,
            || Ok(()),
            |dir| dir.sync_all(),
        )
    }
    fn put_with(
        &self,
        class: ObjectClass,
        digest: &str,
        bytes: &[u8],
        maximum: usize,
        before_publish: impl FnOnce() -> io::Result<()>,
        sync: impl FnOnce(&File) -> io::Result<()>,
    ) -> Result<bool> {
        let name = name(class, digest)?;
        if bytes.len() > maximum {
            return Err(fail("admit immutable input bytes", StoreFailure::Limit));
        }
        if !digest_matches(bytes, digest) {
            return Err(fail(
                "verify supplied input digest",
                StoreFailure::Integrity,
            ));
        }
        let guard = Guard::acquire(&self.root, true)?;
        self.check(&guard)?;
        let directory = self.directory(class);
        if let Some(existing) = open_optional(directory, &name)? {
            verify_bytes(&existing, bytes)?;
            check_entry(directory, &name, &existing, false)?;
            self.check(&guard)?;
            return Ok(false);
        }
        let (temporary, mut file) = stage(directory)?;
        let mut published = false;
        let result: Result<bool> = (|| {
            secure(&file, false)?;
            file.write_all(bytes)
                .map_err(|e| host("write immutable input", e))?;
            file.sync_all()
                .map_err(|e| host("sync immutable input", e))?;
            before_publish().map_err(|e| host("validate input publication", e))?;
            verify_bytes(&file, bytes)?;
            check_entry(directory, &temporary, &file, false)?;
            self.check(&guard)?;
            os::rename_new(directory, &temporary, &name)
                .map_err(|e| host("publish immutable input", e))?;
            published = true;
            sync(directory).map_err(|e| host("sync immutable input publication", e))?;
            Ok(true)
        })();
        match result {
            Ok(value) => Ok(value),
            Err(mut error) => {
                error.published = published;
                if !published
                    && let Err(cleanup) =
                        check_entry(directory, &temporary, &file, false).and_then(|()| {
                            os::unlink(directory, &temporary)
                                .map_err(|e| host("remove staged input", e))
                        })
                {
                    error.cleanup = Some(format!("{}: {:?}", cleanup.stage, cleanup.failure));
                }
                Err(error)
            }
        }
    }
}
fn verify_bytes(file: &File, bytes: &[u8]) -> Result<()> {
    let before = secure(file, false)?;
    if before.len() != bytes.len() as u64 {
        return Err(fail("verify existing input", StoreFailure::Integrity));
    }
    let mut scratch = [0u8; SCRATCH];
    for (i, chunk) in bytes.chunks(SCRATCH).enumerate() {
        file.read_exact_at(&mut scratch[..chunk.len()], (i * SCRATCH) as u64)
            .map_err(|e| host("compare existing input", e))?;
        if &scratch[..chunk.len()] != chunk {
            return Err(fail("verify existing input", StoreFailure::Integrity));
        }
    }
    let mut extra = [0];
    if file
        .read_at(&mut extra, bytes.len() as u64)
        .map_err(|e| host("compare existing input end", e))?
        != 0
        || revision(&before) != revision(&secure(file, false)?)
    {
        return Err(fail("recheck existing input", StoreFailure::Changed));
    }
    Ok(())
}
fn stage(directory: &File) -> Result<(CString, File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for _ in 0..32 {
        let name = cstr(
            format!(
                ".rava.input-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )
            .as_bytes(),
        )
        .map_err(|e| host("name staged input", e))?;
        match open_at(
            directory,
            &name,
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL,
        ) {
            Ok(file) => return Ok((name, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(host("reserve staged input", error)),
        }
    }
    Err(fail("reserve staged input", StoreFailure::Limit))
}
