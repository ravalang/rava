//! The paired allocator: every allocation SQLite makes while a session's thread runs is charged
//! to that session's native byte bound, checked before the memory is taken. Each allocation
//! records its owner, so a free or a reallocation is charged back to the session that made it
//! whichever thread runs it. Memory SQLite takes outside any session, for its own setup, has no
//! owner and is not charged.
#![allow(unsafe_code)]
use libsqlite3_sys as ffi;
use std::{
    cell::RefCell,
    ffi::{c_int, c_void},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

/// One session's native byte bound.
#[derive(Debug)]
pub(crate) struct NativeBudget {
    limit: u64,
    used: AtomicU64,
    /// An allocation was refused because of this bound, so the engine's out-of-memory error is
    /// this request's limit and not the process's.
    refused: AtomicBool,
}

impl NativeBudget {
    pub(crate) fn new(limit: u64) -> Arc<Self> {
        Arc::new(Self {
            limit,
            used: AtomicU64::new(0),
            refused: AtomicBool::new(false),
        })
    }
    pub(crate) fn take_refused(&self) -> bool {
        self.refused.swap(false, Ordering::AcqRel)
    }
    fn reserve(&self, bytes: u64) -> bool {
        let reserved = self
            .used
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(bytes).filter(|next| *next <= self.limit)
            })
            .is_ok();
        if !reserved {
            self.refused.store(true, Ordering::Release);
        }
        reserved
    }
    fn release(&self, bytes: u64) {
        self.used.fetch_sub(bytes, Ordering::AcqRel);
    }
}

thread_local! {
    /// The budget of the session this thread runs.
    static OWNER: RefCell<Option<Arc<NativeBudget>>> = const { RefCell::new(None) };
}

/// Charge this thread's SQLite allocations to `budget` from now on.
pub(crate) fn own(budget: Arc<NativeBudget>) {
    OWNER.with(|owner| *owner.borrow_mut() = Some(budget));
}

/// Each allocation starts with its owner and its size.
#[repr(C)]
struct Header {
    owner: *const NativeBudget,
    size: u64,
}
const HEADER: usize = 16;

/// Install the allocator before SQLite initializes; it is used for the whole process.
pub(crate) fn install() -> Result<(), c_int> {
    static INSTALLED: OnceLock<Result<(), c_int>> = OnceLock::new();
    *INSTALLED.get_or_init(|| {
        let methods = ffi::sqlite3_mem_methods {
            xMalloc: Some(allocate),
            xFree: Some(free),
            xRealloc: Some(reallocate),
            xSize: Some(size),
            xRoundup: Some(round_up),
            xInit: Some(init),
            xShutdown: Some(shutdown),
            pAppData: std::ptr::null_mut(),
        };
        // SAFETY: called once, before any connection; SQLite copies the method table.
        match unsafe {
            ffi::sqlite3_config(
                ffi::SQLITE_CONFIG_MALLOC,
                &methods as *const ffi::sqlite3_mem_methods,
            )
        } {
            ffi::SQLITE_OK => Ok(()),
            code => Err(code),
        }
    })
}

fn current() -> *const NativeBudget {
    OWNER.with(|owner| {
        owner.borrow().as_ref().map_or(std::ptr::null(), |budget| {
            let raw = Arc::into_raw(budget.clone());
            raw
        })
    })
}

unsafe extern "C" fn allocate(bytes: c_int) -> *mut c_void {
    if bytes <= 0 {
        return std::ptr::null_mut();
    }
    let owner = current();
    // SAFETY: `owner` is null or a counted reference taken by `current`.
    if !owner.is_null() && !unsafe { &*owner }.reserve(bytes as u64) {
        // SAFETY: the reference `current` took is given back.
        unsafe { drop(Arc::from_raw(owner)) };
        return std::ptr::null_mut();
    }
    // SAFETY: plain allocation of the header and the requested bytes.
    let block = unsafe { libc::malloc(HEADER + bytes as usize) };
    if block.is_null() {
        if !owner.is_null() {
            // SAFETY: as above.
            unsafe {
                (*owner).release(bytes as u64);
                drop(Arc::from_raw(owner));
            }
        }
        return std::ptr::null_mut();
    }
    // SAFETY: the block holds at least `HEADER` bytes, suitably aligned by `malloc`.
    unsafe {
        block.cast::<Header>().write(Header {
            owner,
            size: bytes as u64,
        });
        block.cast::<u8>().add(HEADER).cast()
    }
}

unsafe extern "C" fn free(pointer: *mut c_void) {
    if pointer.is_null() {
        return;
    }
    // SAFETY: SQLite frees only what `allocate` or `reallocate` returned.
    unsafe {
        let block = pointer.cast::<u8>().sub(HEADER);
        let header = block.cast::<Header>().read();
        if !header.owner.is_null() {
            (*header.owner).release(header.size);
            drop(Arc::from_raw(header.owner));
        }
        libc::free(block.cast());
    }
}

unsafe extern "C" fn reallocate(pointer: *mut c_void, bytes: c_int) -> *mut c_void {
    if pointer.is_null() {
        // SAFETY: a null pointer reallocates nothing.
        return unsafe { allocate(bytes) };
    }
    if bytes <= 0 {
        return std::ptr::null_mut();
    }
    // SAFETY: SQLite reallocates only what this allocator returned.
    unsafe {
        let block = pointer.cast::<u8>().sub(HEADER);
        let header = block.cast::<Header>().read();
        let wanted = bytes as u64;
        // Growth is charged to the allocation's own owner, before the memory is taken.
        if !header.owner.is_null()
            && wanted > header.size
            && !(*header.owner).reserve(wanted - header.size)
        {
            return std::ptr::null_mut();
        }
        let moved = libc::realloc(block.cast(), HEADER + bytes as usize);
        if moved.is_null() {
            if !header.owner.is_null() && wanted > header.size {
                (*header.owner).release(wanted - header.size);
            }
            return std::ptr::null_mut();
        }
        if !header.owner.is_null() && wanted < header.size {
            (*header.owner).release(header.size - wanted);
        }
        moved.cast::<Header>().write(Header {
            owner: header.owner,
            size: wanted,
        });
        moved.cast::<u8>().add(HEADER).cast()
    }
}

unsafe extern "C" fn size(pointer: *mut c_void) -> c_int {
    if pointer.is_null() {
        return 0;
    }
    // SAFETY: as in `free`.
    unsafe {
        pointer
            .cast::<u8>()
            .sub(HEADER)
            .cast::<Header>()
            .read()
            .size as c_int
    }
}

unsafe extern "C" fn round_up(bytes: c_int) -> c_int {
    (bytes + 7) & !7
}

unsafe extern "C" fn init(_: *mut c_void) -> c_int {
    ffi::SQLITE_OK
}

unsafe extern "C" fn shutdown(_: *mut c_void) {}
