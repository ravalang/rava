//! The pinned-directory VFS: every file a database connection opens is resolved against the
//! grant's pinned folder descriptor without following links, checked, and only then handed to
//! SQLite's own unix VFS as a duplicate descriptor, so SQLite's locking, syncing and journal
//! handling run unchanged and no path is ever resolved by the unix VFS. Only a database file
//! and its `-journal` may be opened; growth is checked against the grant's storage totals.
#![allow(unsafe_code)]
use crate::database_policy::valid_name;
use libsqlite3_sys as ffi;
use std::{
    collections::BTreeMap,
    ffi::{CStr, CString, c_char, c_int, c_void},
    os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd},
    path::Path,
    ptr,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

/// The VFS's registered name.
pub(crate) const VFS_NAME: &str = "rava-pinned";
/// Every filename this VFS accepts starts with this prefix, then a context number and a name.
const PREFIX: &str = "/rava-pinned/";

/// A grant's pinned folder, shared by every connection opened under the grant and its
/// narrowings: the folder's descriptor, each database's identity when first opened, and each
/// file's current size.
#[derive(Debug)]
pub(crate) struct Root {
    dir: OwnedFd,
    state: Mutex<RootState>,
}

#[derive(Debug, Default)]
struct RootState {
    identities: BTreeMap<String, (u64, u64)>,
    sizes: BTreeMap<String, u64>,
}

/// One storage total and the database it covers; `None` covers every file of the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StorageTotal {
    pub total: u64,
    pub database: Option<String>,
}

/// What one connection may open: its folder, whether it may write, and the storage totals of
/// its grant's lineage. A connection's filename names its context.
#[derive(Debug)]
pub(crate) struct Context {
    id: u64,
    root: Arc<Root>,
    read_only: bool,
    totals: Vec<StorageTotal>,
    /// A write or open was refused by a storage total, which SQLite reports as `SQLITE_FULL`.
    full: AtomicBool,
}

impl Root {
    /// Pin `folder`: it is opened once, without following a link at its last component.
    pub(crate) fn pin(folder: &Path) -> std::io::Result<Arc<Self>> {
        let path = CString::new(folder.as_os_str().as_encoded_bytes())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        // SAFETY: `path` is a valid NUL-terminated string for the duration of the call.
        let fd = unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `fd` was just opened and is owned by nobody else.
        let dir = unsafe { OwnedFd::from_raw_fd(fd) };
        Ok(Arc::new(Self {
            dir,
            state: Mutex::default(),
        }))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, RootState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Live contexts by number; a context ends when its connection drops it.
fn contexts() -> &'static Mutex<BTreeMap<u64, Weak<Context>>> {
    static CONTEXTS: OnceLock<Mutex<BTreeMap<u64, Weak<Context>>>> = OnceLock::new();
    CONTEXTS.get_or_init(Mutex::default)
}

impl Context {
    pub(crate) fn new(root: Arc<Root>, read_only: bool, totals: Vec<StorageTotal>) -> Arc<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let context = Arc::new(Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            root,
            read_only,
            totals,
            full: AtomicBool::new(false),
        });
        let mut live = contexts().lock().unwrap_or_else(|e| e.into_inner());
        live.retain(|_, weak| weak.strong_count() > 0);
        live.insert(context.id, Arc::downgrade(&context));
        context
    }
    /// The filename that opens `database` in this context.
    pub(crate) fn filename(&self, database: &str) -> String {
        format!("{PREFIX}{}/{database}", self.id)
    }
    /// Whether a storage total refused a write or an open since the last call.
    pub(crate) fn take_full(&self) -> bool {
        self.full.swap(false, Ordering::AcqRel)
    }

    /// Whether `file` may have `size` bytes under every total; records the new size when so.
    fn resize(&self, file: &str, size: u64) -> bool {
        let mut state = self.root.state();
        let current = state.sizes.get(file).copied().unwrap_or(0);
        if size > current {
            let database = file.strip_suffix("-journal").unwrap_or(file);
            for total in &self.totals {
                let used: u64 = state
                    .sizes
                    .iter()
                    .filter(|(name, _)| {
                        total.database.as_deref().is_none_or(|covered| {
                            name.as_str() == covered
                                || name.strip_suffix("-journal") == Some(covered)
                        })
                    })
                    .map(|(_, size)| *size)
                    .sum();
                let covers = total
                    .database
                    .as_deref()
                    .is_none_or(|covered| covered == database);
                if covers && used.saturating_add(size - current) > total.total {
                    self.full.store(true, Ordering::Release);
                    return false;
                }
            }
        }
        state.sizes.insert(file.to_owned(), size);
        true
    }
}

/// The context and file a filename names, refusing every other form.
fn resolve(name: *const c_char) -> Option<(Arc<Context>, String)> {
    if name.is_null() {
        return None;
    }
    // SAFETY: SQLite passes a NUL-terminated filename.
    let text = unsafe { CStr::from_ptr(name) }.to_str().ok()?;
    let rest = text.strip_prefix(PREFIX)?;
    let (id, file) = rest.split_once('/')?;
    let id: u64 = id.parse().ok()?;
    let context = contexts()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)?
        .upgrade()?;
    let database = file.strip_suffix("-journal").unwrap_or(file);
    valid_name(database).then(|| (context, file.to_owned()))
}

/// The VFS file: this header, then the unix VFS's own file in the same allocation.
#[repr(C)]
struct PinnedFile {
    base: ffi::sqlite3_file,
    context: *const Context,
    name: *mut String,
    /// The `/dev/fd/N` path the unix VFS keeps a pointer to while the file is open. It checks
    /// that the file has not moved by that path, so descriptor N stays open until `close`.
    path: [c_char; 32],
    descriptor: c_int,
    inner: *mut ffi::sqlite3_file,
}

const HEADER: usize = std::mem::size_of::<PinnedFile>().next_multiple_of(16);

fn unix() -> *mut ffi::sqlite3_vfs {
    // SAFETY: the name is a valid NUL-terminated string; SQLite returns null or a static VFS.
    unsafe { ffi::sqlite3_vfs_find(c"unix".as_ptr()) }
}

/// Register the VFS once. It is never the default, so a connection reaches it only by name.
pub(crate) fn register() -> Result<(), c_int> {
    static REGISTERED: OnceLock<Result<(), c_int>> = OnceLock::new();
    *REGISTERED.get_or_init(|| {
        let unix = unix();
        if unix.is_null() {
            return Err(ffi::SQLITE_ERROR);
        }
        // SAFETY: `unix` is SQLite's static unix VFS.
        let unix_size = unsafe { (*unix).szOsFile } as usize;
        let vfs = Box::leak(Box::new(ffi::sqlite3_vfs {
            iVersion: 2,
            szOsFile: (HEADER + unix_size) as c_int,
            mxPathname: 512,
            pNext: ptr::null_mut(),
            zName: c"rava-pinned".as_ptr(),
            pAppData: unix.cast(),
            xOpen: Some(open),
            xDelete: Some(delete),
            xAccess: Some(access),
            xFullPathname: Some(full_pathname),
            xDlOpen: None,
            xDlError: None,
            xDlSym: None,
            xDlClose: None,
            xRandomness: Some(randomness),
            xSleep: Some(sleep),
            xCurrentTime: Some(current_time),
            xGetLastError: Some(last_error),
            xCurrentTimeInt64: Some(current_time_int64),
            xSetSystemCall: None,
            xGetSystemCall: None,
            xNextSystemCall: None,
        }));
        // SAFETY: `vfs` is leaked, so it outlives every connection; 0 keeps the default VFS.
        match unsafe { ffi::sqlite3_vfs_register(vfs, 0) } {
            ffi::SQLITE_OK => Ok(()),
            code => Err(code),
        }
    })
}

static METHODS: ffi::sqlite3_io_methods = ffi::sqlite3_io_methods {
    // Version 1: no shared memory and no memory maps, so WAL mode cannot be entered.
    iVersion: 1,
    xClose: Some(close),
    xRead: Some(read),
    xWrite: Some(write),
    xTruncate: Some(truncate),
    xSync: Some(sync),
    xFileSize: Some(file_size),
    xLock: Some(lock),
    xUnlock: Some(unlock),
    xCheckReservedLock: Some(check_reserved_lock),
    xFileControl: Some(file_control),
    xSectorSize: Some(sector_size),
    xDeviceCharacteristics: Some(device_characteristics),
    xShmMap: None,
    xShmLock: None,
    xShmBarrier: None,
    xShmUnmap: None,
    xFetch: None,
    xUnfetch: None,
};

fn sync_directory(context: &Context) {
    // SAFETY: the folder descriptor is open for the context's lifetime.
    unsafe {
        libc::fsync(context.root.dir.as_raw_fd());
    }
}

unsafe extern "C" fn open(
    _vfs: *mut ffi::sqlite3_vfs,
    name: ffi::sqlite3_filename,
    file: *mut ffi::sqlite3_file,
    flags: c_int,
    out_flags: *mut c_int,
) -> c_int {
    // SAFETY: SQLite gives a buffer of `szOsFile` bytes; a null method table tells it that
    // nothing needs closing if the open fails.
    unsafe { (*file).pMethods = ptr::null() };
    let Some((context, file_name)) = resolve(name) else {
        return ffi::SQLITE_CANTOPEN;
    };
    let journal = file_name.ends_with("-journal");
    let wanted = if journal {
        ffi::SQLITE_OPEN_MAIN_JOURNAL
    } else {
        ffi::SQLITE_OPEN_MAIN_DB
    };
    if flags & wanted == 0 {
        return ffi::SQLITE_CANTOPEN;
    }
    let write = flags & ffi::SQLITE_OPEN_READWRITE != 0 && !context.read_only;
    let mut open_flags = libc::O_NOFOLLOW | libc::O_CLOEXEC;
    open_flags |= if write { libc::O_RDWR } else { libc::O_RDONLY };
    if write && flags & ffi::SQLITE_OPEN_CREATE != 0 {
        open_flags |= libc::O_CREAT;
    }
    let Ok(c_name) = CString::new(file_name.as_bytes()) else {
        return ffi::SQLITE_CANTOPEN;
    };
    let dir = context.root.dir.as_raw_fd();
    // SAFETY: `dir` is open and `c_name` is NUL-terminated.
    let existed = unsafe {
        let mut stat: libc::stat = std::mem::zeroed();
        libc::fstatat(dir, c_name.as_ptr(), &mut stat, libc::AT_SYMLINK_NOFOLLOW) == 0
    };
    // SAFETY: as above.
    let fd = unsafe { libc::openat(dir, c_name.as_ptr(), open_flags, 0o600 as libc::c_uint) };
    if fd < 0 {
        return ffi::SQLITE_CANTOPEN;
    }
    // SAFETY: `fd` was just opened and is owned here.
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    // SAFETY: `fd` is open.
    let stat = unsafe {
        let mut stat: libc::stat = std::mem::zeroed();
        if libc::fstat(fd, &mut stat) != 0 {
            return ffi::SQLITE_CANTOPEN;
        }
        stat
    };
    // SAFETY: `geteuid` has no preconditions.
    let owner = unsafe { libc::geteuid() };
    if stat.st_mode & libc::S_IFMT != libc::S_IFREG || stat.st_nlink != 1 || stat.st_uid != owner {
        return ffi::SQLITE_CANTOPEN;
    }
    let identity = (stat.st_dev as u64, stat.st_ino as u64);
    if !journal {
        let mut state = context.root.state();
        match state.identities.get(&file_name) {
            Some(recorded) if *recorded != identity => return ffi::SQLITE_CANTOPEN,
            Some(_) => {}
            None => {
                state.identities.insert(file_name.clone(), identity);
            }
        }
    }
    if !context.resize(&file_name, stat.st_size as u64) {
        return ffi::SQLITE_FULL;
    }
    if !existed {
        sync_directory(&context);
    }
    let mut path = [0 as c_char; 32];
    let text = format!("/dev/fd/{fd}");
    for (slot, byte) in path.iter_mut().zip(text.bytes()) {
        *slot = byte as c_char;
    }
    // SAFETY: the inner file lies `HEADER` bytes into SQLite's buffer of `szOsFile` bytes.
    let inner = unsafe { file.cast::<u8>().add(HEADER).cast::<ffi::sqlite3_file>() };
    let unix = unix();
    let mut inner_flags = flags;
    if !write {
        inner_flags = (inner_flags & !(ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE))
            | ffi::SQLITE_OPEN_READONLY;
    }
    // SAFETY: `unix` is SQLite's unix VFS; `path` outlives the inner file because both live in
    // the same allocation, and the descriptor it names stays open until the call returns.
    let code = unsafe {
        let pinned = file.cast::<PinnedFile>();
        (*pinned).path = path;
        ((*unix).xOpen.expect("unix xOpen"))(
            unix,
            (*pinned).path.as_ptr(),
            inner,
            inner_flags,
            out_flags,
        )
    };
    if code != ffi::SQLITE_OK {
        return code;
    }
    let descriptor = owned.into_raw_fd();
    // SAFETY: `file` is SQLite's buffer and the inner file is open.
    unsafe {
        let pinned = file.cast::<PinnedFile>();
        (*pinned).context = Arc::into_raw(context);
        (*pinned).name = Box::into_raw(Box::new(file_name));
        (*pinned).inner = inner;
        (*pinned).descriptor = descriptor;
        (*pinned).base.pMethods = &METHODS;
    }
    ffi::SQLITE_OK
}

unsafe extern "C" fn delete(
    _vfs: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    sync_dir: c_int,
) -> c_int {
    let Some((context, file_name)) = resolve(name) else {
        return ffi::SQLITE_IOERR_DELETE;
    };
    // Only a journal is ever deleted; a database file never is.
    if !file_name.ends_with("-journal") || context.read_only {
        return ffi::SQLITE_IOERR_DELETE;
    }
    let Ok(c_name) = CString::new(file_name.as_bytes()) else {
        return ffi::SQLITE_IOERR_DELETE;
    };
    // SAFETY: the folder descriptor is open and `c_name` is NUL-terminated.
    if unsafe { libc::unlinkat(context.root.dir.as_raw_fd(), c_name.as_ptr(), 0) } != 0 {
        return if std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT) {
            ffi::SQLITE_IOERR_DELETE_NOENT
        } else {
            ffi::SQLITE_IOERR_DELETE
        };
    }
    context.root.state().sizes.remove(&file_name);
    if sync_dir != 0 {
        sync_directory(&context);
    }
    ffi::SQLITE_OK
}

unsafe extern "C" fn access(
    _vfs: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    flags: c_int,
    result: *mut c_int,
) -> c_int {
    let mut found = 0;
    if let Some((context, file_name)) = resolve(name)
        && let Ok(c_name) = CString::new(file_name.as_bytes())
    {
        // SAFETY: the folder descriptor is open and `c_name` is NUL-terminated.
        let regular = unsafe {
            let mut stat: libc::stat = std::mem::zeroed();
            libc::fstatat(
                context.root.dir.as_raw_fd(),
                c_name.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            ) == 0
                && stat.st_mode & libc::S_IFMT == libc::S_IFREG
        };
        found =
            c_int::from(regular && (flags != ffi::SQLITE_ACCESS_READWRITE || !context.read_only));
    }
    // SAFETY: SQLite passes a valid output pointer.
    unsafe { *result = found };
    ffi::SQLITE_OK
}

unsafe extern "C" fn full_pathname(
    _vfs: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    size: c_int,
    out: *mut c_char,
) -> c_int {
    // Names are already absolute in this VFS's own space; they are copied unchanged.
    // SAFETY: SQLite passes a NUL-terminated name and an output buffer of `size` bytes.
    unsafe {
        let bytes = CStr::from_ptr(name).to_bytes_with_nul();
        if bytes.len() > size as usize {
            return ffi::SQLITE_CANTOPEN;
        }
        ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), out, bytes.len());
    }
    ffi::SQLITE_OK
}

unsafe extern "C" fn randomness(
    vfs: *mut ffi::sqlite3_vfs,
    size: c_int,
    out: *mut c_char,
) -> c_int {
    // SAFETY: `pAppData` is the unix VFS.
    unsafe {
        let unix = (*vfs).pAppData.cast::<ffi::sqlite3_vfs>();
        ((*unix).xRandomness.expect("unix xRandomness"))(unix, size, out)
    }
}

unsafe extern "C" fn sleep(vfs: *mut ffi::sqlite3_vfs, microseconds: c_int) -> c_int {
    // SAFETY: `pAppData` is the unix VFS.
    unsafe {
        let unix = (*vfs).pAppData.cast::<ffi::sqlite3_vfs>();
        ((*unix).xSleep.expect("unix xSleep"))(unix, microseconds)
    }
}

unsafe extern "C" fn current_time(vfs: *mut ffi::sqlite3_vfs, out: *mut f64) -> c_int {
    // SAFETY: `pAppData` is the unix VFS.
    unsafe {
        let unix = (*vfs).pAppData.cast::<ffi::sqlite3_vfs>();
        ((*unix).xCurrentTime.expect("unix xCurrentTime"))(unix, out)
    }
}

unsafe extern "C" fn current_time_int64(vfs: *mut ffi::sqlite3_vfs, out: *mut i64) -> c_int {
    // SAFETY: `pAppData` is the unix VFS.
    unsafe {
        let unix = (*vfs).pAppData.cast::<ffi::sqlite3_vfs>();
        ((*unix).xCurrentTimeInt64.expect("unix xCurrentTimeInt64"))(unix, out)
    }
}

unsafe extern "C" fn last_error(
    vfs: *mut ffi::sqlite3_vfs,
    size: c_int,
    out: *mut c_char,
) -> c_int {
    // SAFETY: `pAppData` is the unix VFS.
    unsafe {
        let unix = (*vfs).pAppData.cast::<ffi::sqlite3_vfs>();
        match (*unix).xGetLastError {
            Some(get) => get(unix, size, out),
            None => 0,
        }
    }
}

/// The pinned header and the unix VFS's file of an open file.
///
/// # Safety
/// `file` must be a file this VFS opened successfully and not yet closed.
unsafe fn parts<'a>(file: *mut ffi::sqlite3_file) -> (&'a PinnedFile, *mut ffi::sqlite3_file) {
    // SAFETY: guaranteed by the caller.
    unsafe {
        let pinned = &*file.cast::<PinnedFile>();
        (pinned, pinned.inner)
    }
}

macro_rules! inner {
    ($file:expr, $method:ident $(, $arg:expr)*) => {{
        // SAFETY: SQLite calls these methods only on files this VFS opened.
        unsafe {
            let (_, inner) = parts($file);
            ((*(*inner).pMethods).$method.expect(stringify!($method)))(inner $(, $arg)*)
        }
    }};
}

unsafe extern "C" fn close(file: *mut ffi::sqlite3_file) -> c_int {
    let code = inner!(file, xClose);
    // SAFETY: the file was opened by `open`, which stored these with `into_raw`.
    unsafe {
        let pinned = &mut *file.cast::<PinnedFile>();
        drop(Arc::from_raw(pinned.context));
        drop(Box::from_raw(pinned.name));
        drop(OwnedFd::from_raw_fd(pinned.descriptor));
        pinned.base.pMethods = ptr::null();
    }
    code
}

unsafe extern "C" fn read(
    file: *mut ffi::sqlite3_file,
    buffer: *mut c_void,
    amount: c_int,
    offset: i64,
) -> c_int {
    inner!(file, xRead, buffer, amount, offset)
}

unsafe extern "C" fn write(
    file: *mut ffi::sqlite3_file,
    buffer: *const c_void,
    amount: c_int,
    offset: i64,
) -> c_int {
    // SAFETY: SQLite calls this only on files this VFS opened.
    let (pinned, _) = unsafe { parts(file) };
    // SAFETY: `context` and `name` live until `close`.
    let (context, name) = unsafe { (&*pinned.context, &*pinned.name) };
    let end = (offset.max(0) as u64).saturating_add(amount.max(0) as u64);
    let before = context.root.state().sizes.get(name).copied().unwrap_or(0);
    if end > before && !context.resize(name, end) {
        return ffi::SQLITE_FULL;
    }
    let code = inner!(file, xWrite, buffer, amount, offset);
    if code != ffi::SQLITE_OK && end > before {
        context.root.state().sizes.insert(name.clone(), before);
    }
    code
}

unsafe extern "C" fn truncate(file: *mut ffi::sqlite3_file, size: i64) -> c_int {
    let code = inner!(file, xTruncate, size);
    if code == ffi::SQLITE_OK {
        // SAFETY: SQLite calls this only on files this VFS opened.
        let (pinned, _) = unsafe { parts(file) };
        // SAFETY: `context` and `name` live until `close`.
        let (context, name) = unsafe { (&*pinned.context, &*pinned.name) };
        context
            .root
            .state()
            .sizes
            .insert(name.clone(), size.max(0) as u64);
    }
    code
}

unsafe extern "C" fn sync(file: *mut ffi::sqlite3_file, flags: c_int) -> c_int {
    inner!(file, xSync, flags)
}

unsafe extern "C" fn file_size(file: *mut ffi::sqlite3_file, size: *mut i64) -> c_int {
    inner!(file, xFileSize, size)
}

unsafe extern "C" fn lock(file: *mut ffi::sqlite3_file, level: c_int) -> c_int {
    inner!(file, xLock, level)
}

unsafe extern "C" fn unlock(file: *mut ffi::sqlite3_file, level: c_int) -> c_int {
    inner!(file, xUnlock, level)
}

unsafe extern "C" fn check_reserved_lock(
    file: *mut ffi::sqlite3_file,
    result: *mut c_int,
) -> c_int {
    inner!(file, xCheckReservedLock, result)
}

unsafe extern "C" fn file_control(
    file: *mut ffi::sqlite3_file,
    op: c_int,
    argument: *mut c_void,
) -> c_int {
    inner!(file, xFileControl, op, argument)
}

unsafe extern "C" fn sector_size(file: *mut ffi::sqlite3_file) -> c_int {
    inner!(file, xSectorSize)
}

unsafe extern "C" fn device_characteristics(file: *mut ffi::sqlite3_file) -> c_int {
    inner!(file, xDeviceCharacteristics)
}
