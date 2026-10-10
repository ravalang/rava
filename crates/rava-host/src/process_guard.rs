//! The process settlement guard (Design 63 section 4, "Mandatory process
//! settlement guard"; Design 112, WP06 increment 3), in its `local-watchdog`
//! mode.
//!
//! One dedicated thread per process observes a bounded table of tickets. A
//! potentially blocking operation or scope reserves a ticket before external
//! admission and arms it with its own deadline, if finite, and the cleanup
//! grace. Its deadline or a cancellation request starts the cleanup interval;
//! only established settlement disarms the ticket. When an interval runs out
//! while its ticket is still armed, the watchdog attempts one nonblocking write
//! of a fixed line to standard error and ends the process with `_exit(1)`,
//! which runs no destructor, atexit handler or flush. This is a fail-stop
//! policy under ordinary scheduling, not a real-time guarantee.
#![allow(unsafe_code)]
use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant},
};

/// The line the watchdog writes before it stops the process.
pub const STALLED_LINE: &[u8] =
    b"rava: work did not settle within its cleanup grace; the process is stopped\n";
/// Tickets the process may hold at once; reservations beyond it are refused.
pub const MAX_TICKETS: usize = 16_384;

/// Why the guard cannot serve a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardError {
    /// The watchdog thread could not be started.
    Startup,
    /// Every ticket slot is reserved.
    Full,
}

#[derive(Default)]
struct Slot {
    generation: u64,
    reserved: bool,
    /// When the cleanup interval starts by deadline, if the work has one.
    deadline: Option<Instant>,
    /// When cancellation was requested, if it was.
    cancelled: Option<Instant>,
    grace: Duration,
    cancellation: Option<crate::transport::Cancellation>,
}
impl Slot {
    /// When the process stops unless this ticket settles first.
    fn stop_at(&self) -> Option<Instant> {
        let start = match (self.deadline, self.cancelled) {
            (Some(deadline), Some(cancelled)) => deadline.min(cancelled),
            (start, None) | (None, start) => start?,
        };
        Some(start.checked_add(self.grace).unwrap_or(start))
    }
}

#[derive(Default)]
struct Table {
    slots: Vec<Slot>,
    free: Vec<usize>,
}

struct Shared {
    table: Mutex<Table>,
    wake: Condvar,
}
impl Shared {
    fn table(&self) -> MutexGuard<'_, Table> {
        // A panic while holding the table leaves consistent slots; keep going.
        self.table
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The process's watchdog. Copies refer to the same thread and table.
#[derive(Clone)]
pub struct ProcessGuard {
    shared: Arc<Shared>,
}
impl std::fmt::Debug for ProcessGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProcessGuard(local-watchdog)")
    }
}

static LOCAL: OnceLock<Result<ProcessGuard, GuardError>> = OnceLock::new();

impl ProcessGuard {
    /// The process's local watchdog, started on first use.
    pub fn local() -> Result<Self, GuardError> {
        LOCAL
            .get_or_init(|| {
                let shared = Arc::new(Shared {
                    table: Mutex::new(Table::default()),
                    wake: Condvar::new(),
                });
                let watched = shared.clone();
                std::thread::Builder::new()
                    .name("rava-process-guard".into())
                    .stack_size(64 * 1024)
                    .spawn(move || watch(&watched))
                    .map(|_| ProcessGuard { shared })
                    .map_err(|_| GuardError::Startup)
            })
            .clone()
    }

    /// Reserve a ticket before admitting work that may block.
    pub fn reserve(&self, grace: Duration) -> Result<Ticket, GuardError> {
        let mut table = self.shared.table();
        let index = match table.free.pop() {
            Some(index) => index,
            None if table.slots.len() < MAX_TICKETS => {
                table.slots.push(Slot::default());
                table.slots.len() - 1
            }
            None => return Err(GuardError::Full),
        };
        let slot = &mut table.slots[index];
        slot.generation += 1;
        slot.reserved = true;
        slot.deadline = None;
        slot.cancelled = None;
        slot.cancellation = None;
        slot.grace = grace;
        Ok(Ticket {
            shared: self.shared.clone(),
            index,
            generation: slot.generation,
            settled: false,
        })
    }

    /// Reserved tickets, for tests and reports.
    pub fn reserved(&self) -> usize {
        let table = self.shared.table();
        table.slots.len() - table.free.len()
    }
}

/// One reservation in the guard's table.
pub struct Ticket {
    shared: Arc<Shared>,
    index: usize,
    generation: u64,
    settled: bool,
}
impl std::fmt::Debug for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ticket")
            .field("index", &self.index)
            .finish()
    }
}
impl Ticket {
    fn update(&self, change: impl FnOnce(&mut Slot)) {
        let mut table = self.shared.table();
        if let Some(slot) = table
            .slots
            .get_mut(self.index)
            .filter(|slot| slot.reserved && slot.generation == self.generation)
        {
            change(slot);
        }
        drop(table);
        self.shared.wake.notify_one();
    }
    /// The work's own deadline: when it passes, the cleanup interval starts.
    pub fn deadline(&self, at: Instant) {
        self.update(|slot| slot.deadline = Some(slot.deadline.map_or(at, |d| d.min(at))));
    }
    /// A cancellation request starts the cleanup interval now.
    pub fn cancel(&self) {
        let now = Instant::now();
        self.update(|slot| {
            slot.cancelled.get_or_insert(now);
        });
    }
    /// Observe the task's cancellation even while its OS call cannot poll.
    pub fn observe(&self, cancellation: &crate::transport::Cancellation) {
        self.update(|slot| slot.cancellation = Some(cancellation.clone()));
    }
    /// Established settlement: the ticket is disarmed and its slot returned.
    pub fn settle(mut self) {
        self.release();
    }
    fn release(&mut self) {
        self.settled = true;
        let mut table = self.shared.table();
        if let Some(slot) = table
            .slots
            .get_mut(self.index)
            .filter(|slot| slot.reserved && slot.generation == self.generation)
        {
            *slot = Slot {
                generation: slot.generation,
                ..Slot::default()
            };
            table.free.push(self.index);
        }
    }
}
impl Drop for Ticket {
    /// A ticket dropped before its interval started never armed the guard; one
    /// dropped after it started stays armed, since nothing established
    /// settlement.
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        let started = {
            let mut table = self.shared.table();
            if let Some(slot) = table.slots.get_mut(self.index) {
                // An observed ticket was admitted to blocking work. Unwinding
                // without settlement starts cleanup rather than silently freeing it.
                if slot.cancellation.is_some() {
                    slot.cancelled.get_or_insert_with(Instant::now);
                }
                slot.stop_at().is_some()
            } else {
                false
            }
        };
        self.shared.wake.notify_one();
        if !started {
            self.release();
        }
    }
}

fn watch(shared: &Shared) {
    let mut table = shared.table();
    loop {
        let now = Instant::now();
        let mut observing = false;
        for slot in table.slots.iter_mut().filter(|slot| slot.reserved) {
            if let Some(cancellation) = &slot.cancellation {
                observing = true;
                if cancellation.is_cancelled() {
                    slot.cancelled.get_or_insert(now);
                }
            }
        }
        let next = table
            .slots
            .iter()
            .filter(|slot| slot.reserved)
            .filter_map(Slot::stop_at)
            .min();
        let next = if observing {
            let poll = now + Duration::from_millis(20);
            Some(next.map_or(poll, |at| at.min(poll)))
        } else {
            next
        };
        table = match next {
            Some(at) if at <= now => stop(),
            Some(at) => {
                shared
                    .wake
                    .wait_timeout(table, at - now)
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .0
            }
            None => shared
                .wake
                .wait(table)
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        };
    }
}

/// Write the fixed line if standard error can take it now, then end the
/// process. The calls are async-signal-safe and run no Rust teardown.
fn stop() -> ! {
    let mut descriptor = libc::pollfd {
        fd: libc::STDERR_FILENO,
        events: libc::POLLOUT,
        revents: 0,
    };
    // SAFETY: `descriptor` is a valid pollfd for the duration of the call, and
    // a zero timeout never blocks.
    let ready = unsafe { libc::poll(&mut descriptor, 1, 0) } == 1
        && descriptor.revents & libc::POLLOUT != 0;
    if ready {
        // SAFETY: the buffer is a static byte string of the given length; one
        // write is attempted and its result is not needed.
        unsafe {
            libc::write(
                libc::STDERR_FILENO,
                STALLED_LINE.as_ptr().cast(),
                STALLED_LINE.len(),
            );
        }
    }
    // SAFETY: `_exit` ends the process immediately; Design 63 requires that no
    // destructor, atexit handler or buffered flush runs after the grace.
    unsafe { libc::_exit(1) }
}
