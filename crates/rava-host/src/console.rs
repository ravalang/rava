//! Explicit console streams and terminal observations (Design 125).
use super::*;
use crate::{
    extensions::{CloseFailure, Commitment, ResourceDriver, ResourceRef, Settlement, TaskId},
    files::{Budget, Failure},
    io::{ByteDriver, DomainValue, FlushStop, IoStop, ReadStop, Waiting, WriteStop},
    process_guard::Ticket,
};
use std::{
    io::{Read, Write},
    sync::{OnceLock, atomic::AtomicU8},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Issue {
    Denied,
    Busy,
    Unavailable,
    BrokenPipe,
    TooLarge,
    Other(&'static str),
    InvalidExitCode,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Input,
    Output,
    Error,
}
impl Channel {
    fn index(self) -> usize {
        match self {
            Self::Input => 0,
            Self::Output => 1,
            Self::Error => 2,
        }
    }
}
/// The actions a launch policy's console grant lists. A legacy grant has none: it opens every
/// channel, and its allowance counts bytes read and written together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConsoleActions {
    /// Standard input.
    pub read: bool,
    /// Standard output and standard error.
    pub write: bool,
}
impl ConsoleActions {
    pub const BOTH: Self = Self {
        read: true,
        write: true,
    };
    /// The listed actions in schema 2 spelling.
    pub fn names(self) -> Vec<&'static str> {
        [(self.read, "read"), (self.write, "write")]
            .into_iter()
            .filter_map(|(held, name)| held.then_some(name))
            .collect()
    }
    fn allows(self, channel: Channel) -> bool {
        if channel == Channel::Input {
            self.read
        } else {
            self.write
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerminalInfo {
    pub terminal: bool,
    pub columns: Option<usize>,
}
#[derive(Debug)]
pub struct MemoryConsole {
    input: Vec<u8>,
    offset: Mutex<usize>,
    output: [Mutex<Vec<u8>>; 2],
    terminal: [TerminalInfo; 3],
    failing_flushes: AtomicBool,
    failing_closes: AtomicBool,
}
impl MemoryConsole {
    fn new(input: Vec<u8>, terminal: [TerminalInfo; 3]) -> Self {
        Self {
            input,
            offset: Mutex::new(0),
            output: Default::default(),
            terminal,
            failing_flushes: AtomicBool::new(false),
            failing_closes: AtomicBool::new(false),
        }
    }
    /// Make later flushes of output writers fail with `Other("flush")`, receipt unknown,
    /// as an adapter failure a test can choose.
    pub fn fail_flushes(&self, fail: bool) {
        self.failing_flushes.store(fail, Ordering::Release);
    }
    /// Make later closes of console streams fail; the direction is released either way.
    pub fn fail_closes(&self, fail: bool) {
        self.failing_closes.store(fail, Ordering::Release);
    }
    pub fn output(&self, channel: Channel) -> Vec<u8> {
        assert_ne!(channel, Channel::Input);
        self.output[channel.index() - 1]
            .lock()
            .expect("memory console output")
            .clone()
    }
}
#[derive(Clone, Debug)]
pub(crate) struct ConsoleState {
    leases: Arc<AtomicU8>,
    memory: Option<Arc<MemoryConsole>>,
}
impl ConsoleState {
    pub(crate) fn real() -> Self {
        static LEASES: OnceLock<Arc<AtomicU8>> = OnceLock::new();
        Self {
            leases: LEASES.get_or_init(|| Arc::new(AtomicU8::new(0))).clone(),
            memory: None,
        }
    }
    pub(crate) fn memory() -> Self {
        Self {
            leases: Arc::new(AtomicU8::new(0)),
            memory: Some(Arc::new(MemoryConsole::new(
                Vec::new(),
                [TerminalInfo::default(); 3],
            ))),
        }
    }
    fn acquire(&self, channel: Channel) -> Result<Lease, Issue> {
        let bit = 1 << channel.index();
        self.leases
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |v| {
                (v & bit == 0).then_some(v | bit)
            })
            .map_err(|_| Issue::Busy)?;
        Ok(Lease {
            bit,
            mask: self.leases.clone(),
        })
    }
}
struct Lease {
    bit: u8,
    mask: Arc<AtomicU8>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.mask.fetch_and(!self.bit, Ordering::AcqRel);
    }
}
// Reservations hold no lock during host I/O. Unused allowance returns on every
// exit, while actual transferred bytes remain spent across channel owners.
struct TransferBudget {
    used: Arc<AtomicUsize>,
    remaining: usize,
}
impl TransferBudget {
    fn reserve(used: &Arc<AtomicUsize>, maximum: usize, requested: usize) -> Self {
        let previous = used
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                Some(n + requested.min(maximum.saturating_sub(n)))
            })
            .expect("infallible update");
        Self {
            used: used.clone(),
            remaining: requested.min(maximum.saturating_sub(previous)),
        }
    }
    fn commit(&mut self, count: usize) {
        self.remaining -= count;
    }
    /// Returns at once what is reserved beyond `limit`.
    fn shrink_to(&mut self, limit: usize) {
        if self.remaining > limit {
            self.used
                .fetch_sub(self.remaining - limit, Ordering::AcqRel);
            self.remaining = limit;
        }
    }
}
impl Drop for TransferBudget {
    fn drop(&mut self) {
        self.used.fetch_sub(self.remaining, Ordering::AcqRel);
    }
}
/// Readiness precedes every attempt, including an interrupted syscall retry.
fn retry_read(
    mut ready: impl FnMut() -> Result<(), IoStop>,
    mut read: impl FnMut() -> std::io::Result<usize>,
) -> Result<usize, IoStop> {
    loop {
        ready()?;
        match read() {
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(issue(e)),
        }
    }
}
struct ConsoleDriver {
    file: Option<std::fs::File>,
    memory: Option<Arc<MemoryConsole>>,
    channel: Channel,
    lease: Option<Lease>,
    cleanup: Option<Ticket>,
    maximum: usize,
    quota: Arc<AtomicUsize>,
    /// A legacy grant counts standard input against `maximum` as well as writes.
    count_reads: bool,
    /// Totals narrowings added to the grant's own `maximum`; they count writes only.
    limits: crate::ledger::Ledgers,
    active: Vec<Arc<AtomicBool>>,
    chunk: usize,
    accepted: usize,
    ended: bool,
}
impl ConsoleDriver {
    fn ready(&self, waiting: &Waiting<'_>) -> Result<(), IoStop> {
        if self.active.iter().any(|v| !v.load(Ordering::Acquire)) {
            return Err(IoStop::Denied);
        }
        if waiting.cancellation.is_cancelled() {
            return Err(IoStop::Cancelled);
        }
        if waiting.wait != EffectiveWait::Unbounded {
            return Err(IoStop::UnsupportedWait);
        }
        if self.lease.is_none() {
            return Err(IoStop::Closed);
        }
        Ok(())
    }
    fn settle(&mut self) {
        if self.lease.is_none() {
            return;
        }
        let c = transport::Cancellation::default();
        if let Some(ticket) = &self.cleanup {
            ticket.observe(&c);
        }
        c.cancel();
        self.file.take();
        self.lease.take();
        if let Some(ticket) = self.cleanup.take() {
            ticket.settle();
        }
    }
}
impl Drop for ConsoleDriver {
    fn drop(&mut self) {
        self.settle();
    }
}
impl ResourceDriver for ConsoleDriver {
    fn close(&mut self) -> Result<Settlement, CloseFailure> {
        self.settle();
        if let Some(memory) = &self.memory
            && memory.failing_closes.load(Ordering::Acquire)
        {
            return Err(CloseFailure {
                commitment: Commitment::Committed,
                reason: "close",
            });
        }
        Ok(Settlement {
            commitment: Commitment::Committed,
            detail: "console direction released".into(),
        })
    }
    fn close_reason(&self, _: &CloseFailure) -> DomainValue {
        DomainValue::Console(Issue::Other("close"))
    }
    fn cancel(&mut self) {}
    fn release(&mut self) {
        self.settle();
    }
    fn bytes(&mut self) -> Option<&mut dyn ByteDriver> {
        Some(self)
    }
}
fn issue(error: std::io::Error) -> IoStop {
    IoStop::Domain(DomainValue::Console(
        if error.kind() == std::io::ErrorKind::BrokenPipe {
            Issue::BrokenPipe
        } else {
            Issue::Other("console-io")
        },
    ))
}
impl ByteDriver for ConsoleDriver {
    fn read_bound(&self) -> usize {
        if self.channel == Channel::Input {
            self.chunk
        } else {
            0
        }
    }
    fn read(&mut self, maximum: usize, waiting: &Waiting<'_>) -> Result<Option<Vec<u8>>, ReadStop> {
        let stop = |reason| ReadStop {
            reason,
            content: Vec::new(),
        };
        self.ready(waiting).map_err(stop)?;
        if self.channel != Channel::Input {
            return Err(stop(IoStop::Closed));
        }
        if self.ended {
            return Ok(None);
        }
        let mut quota = self
            .count_reads
            .then(|| TransferBudget::reserve(&self.quota, self.maximum, maximum));
        let maximum = quota.as_ref().map_or(maximum, |q| q.remaining);
        if maximum == 0 {
            return Err(stop(IoStop::Domain(DomainValue::Console(Issue::TooLarge))));
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(maximum).map_err(|_| {
            stop(IoStop::Domain(DomainValue::Console(Issue::Other(
                "allocation",
            ))))
        })?;
        if let Some(memory) = &self.memory {
            let mut offset = memory.offset.lock().map_err(|_| {
                stop(IoStop::Domain(DomainValue::Console(Issue::Other(
                    "input-lock",
                ))))
            })?;
            let count = maximum.min(memory.input.len().saturating_sub(*offset));
            bytes.extend_from_slice(&memory.input[*offset..*offset + count]);
            *offset += count;
        } else {
            bytes.resize(maximum, 0);
            let active = &self.active;
            let file = self.file.as_mut().ok_or_else(|| stop(IoStop::Closed))?;
            let count = retry_read(
                || {
                    if active.iter().any(|v| !v.load(Ordering::Acquire)) {
                        return Err(IoStop::Denied);
                    }
                    if waiting.cancellation.is_cancelled() {
                        return Err(IoStop::Cancelled);
                    }
                    Ok(())
                },
                || file.read(&mut bytes),
            )
            .map_err(stop)?;
            bytes.truncate(count);
        }
        if let Some(quota) = &mut quota {
            quota.commit(bytes.len());
        }
        if bytes.is_empty() {
            self.ended = true;
            Ok(None)
        } else {
            Ok(Some(bytes))
        }
    }
    fn write(&mut self, content: &[u8], waiting: &Waiting<'_>) -> Result<(), WriteStop> {
        let stop = |reason, accepted| WriteStop {
            reason,
            accepted,
            uncertain: 0,
        };
        self.ready(waiting).map_err(|r| stop(r, 0))?;
        if self.channel == Channel::Input {
            return Err(stop(IoStop::Closed, 0));
        }
        let mut quota = TransferBudget::reserve(&self.quota, self.maximum, content.len());
        let mut limit = self.limits.reserve(quota.remaining as u64);
        quota.shrink_to(usize::try_from(limit.remaining()).unwrap_or(usize::MAX));
        let allowed = quota.remaining;
        let mut accepted = 0;
        while accepted < allowed {
            self.ready(waiting).map_err(|r| stop(r, accepted))?;
            let part = &content[accepted..allowed.min(accepted.saturating_add(self.chunk))];
            let count = if let Some(memory) = &self.memory {
                let mut out = memory.output[self.channel.index() - 1]
                    .lock()
                    .map_err(|_| {
                        stop(
                            IoStop::Domain(DomainValue::Console(Issue::Other("output-lock"))),
                            accepted,
                        )
                    })?;
                out.try_reserve_exact(part.len()).map_err(|_| {
                    stop(
                        IoStop::Domain(DomainValue::Console(Issue::Other("allocation"))),
                        accepted,
                    )
                })?;
                out.extend_from_slice(part);
                part.len()
            } else {
                match self
                    .file
                    .as_mut()
                    .ok_or_else(|| stop(IoStop::Closed, accepted))?
                    .write(part)
                {
                    Ok(0) => {
                        return Err(stop(
                            IoStop::Domain(DomainValue::Console(Issue::Other("write-zero"))),
                            accepted,
                        ));
                    }
                    Ok(n) => n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(stop(issue(e), accepted)),
                }
            };
            accepted += count;
            quota.commit(count);
            limit.commit(count as u64);
            self.accepted += count;
        }
        if accepted < content.len() {
            return Err(stop(
                IoStop::Domain(DomainValue::Console(Issue::TooLarge)),
                accepted,
            ));
        }
        Ok(())
    }
    fn flush(&mut self, waiting: &Waiting<'_>) -> Result<DomainValue, FlushStop> {
        self.ready(waiting).map_err(|reason| FlushStop {
            reason,
            completed: None,
        })?;
        if self.channel == Channel::Input {
            return Err(FlushStop {
                reason: IoStop::Closed,
                completed: None,
            });
        }
        if let Some(memory) = &self.memory
            && memory.failing_flushes.load(Ordering::Acquire)
        {
            return Err(FlushStop {
                reason: IoStop::Domain(DomainValue::Console(Issue::Other("flush"))),
                completed: None,
            });
        }
        Ok(DomainValue::ConsoleReceipt(self.accepted))
    }
}
impl Host {
    pub fn install_console_memory(
        &mut self,
        input: Vec<u8>,
        terminal: [TerminalInfo; 3],
    ) -> Result<Arc<MemoryConsole>, HostError> {
        if !self.memory
            || self.console.leases.load(Ordering::Acquire) != 0
            || !self.entries.is_empty()
        {
            return Err(HostError::state(
                "install console fixture",
                "console authority already exists or host is real",
                "Use a fresh memory host.",
            ));
        }
        let memory = Arc::new(MemoryConsole::new(input, terminal));
        self.console.memory = Some(memory.clone());
        Ok(memory)
    }
    pub fn console_terminal(
        &self,
        grant: Grant,
        channel: Channel,
        b: &mut Budget<'_>,
    ) -> files::Result<Result<TerminalInfo, Issue>> {
        match self.entry(grant, Kind::Console) {
            Ok(entry) if entry.console.is_none_or(|a| a.allows(channel)) => {}
            _ => return Ok(Err(Issue::Denied)),
        }
        b.active = self.file_active(grant, Kind::Console)?;
        b.visit(1)?;
        let ticket = self.file_guard(b.cancellation)?;
        let result = if let Some(memory) = &self.console.memory {
            Ok(memory.terminal[channel.index()])
        } else {
            crate::console_unix::terminal(channel.index() as i32)
        };
        ticket.settle();
        b.visit(0)?;
        Ok(result)
    }
    pub fn open_console(
        &self,
        grant: Grant,
        channel: Channel,
        task: TaskId,
        b: &mut Budget<'_>,
    ) -> files::Result<Result<ResourceRef, Issue>> {
        let entry = match self.entry(grant, Kind::Console) {
            Ok(e) if e.console.is_none_or(|a| a.allows(channel)) => e,
            _ => return Ok(Err(Issue::Denied)),
        };
        let policy = self.io_work().ok_or(Failure::GuardUnavailable)?;
        b.hold(
            16_384usize
                .checked_add(
                    policy
                        .call_buffer_bytes
                        .checked_mul(2)
                        .ok_or(Failure::Allocation)?,
                )
                .ok_or(Failure::Allocation)?,
        )?;
        b.active = self.file_active(grant, Kind::Console)?;
        b.visit(1)?;
        let table_grant = self.file_table_grant(grant, Kind::Console)?;
        let kind = if channel == Channel::Input {
            "Rava.IO.Reader"
        } else {
            "Rava.IO.Writer"
        };
        let reservation = self
            .table()
            .map_err(|_| Failure::GuardUnavailable)?
            .reserve_resource(table_grant, kind, task, b)?;
        let permit = self
            .table()
            .map_err(|_| Failure::GuardUnavailable)?
            .reserve_direction(task, policy.io_directions_per_task, b)?;
        let lease = match self.console.acquire(channel) {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let cleanup = policy
            .process_guard
            .reserve(policy.cleanup_grace)
            .map_err(|_| Failure::GuardUnavailable)?;
        let ticket = self.file_guard(b.cancellation)?;
        let acquired = (|| {
            b.visit(0)?;
            let file = if self.console.memory.is_none() {
                match crate::console_unix::duplicate(
                    channel.index() as i32,
                    channel != Channel::Input,
                ) {
                    Ok(f) => Some(f),
                    Err(e) => return Ok(Err(e)),
                }
            } else {
                None
            };
            let mut driver: Option<Box<dyn ResourceDriver>> = Some(Box::new(ConsoleDriver {
                file,
                memory: self.console.memory.clone(),
                channel,
                lease: Some(lease),
                cleanup: Some(cleanup),
                maximum: entry.request.maximum,
                quota: entry.cells.clone(),
                count_reads: entry.console.is_none(),
                limits: entry.write_limits.clone(),
                active: b.active.clone(),
                chunk: policy.call_buffer_bytes,
                accepted: 0,
                ended: false,
            }));
            let result = (|| {
                b.visit(0)?;
                let mut table = self.table().map_err(|_| Failure::GuardUnavailable)?;
                b.visit(0)?;
                Ok(table
                    .publish_reserved(reservation, task, b.bytes as u64, &mut driver)
                    .map_err(|_| Issue::Denied))
            })();
            drop(permit);
            if let Some(mut driver) = driver {
                driver.release();
            }
            result
        })();
        ticket.settle();
        acquired
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_quota_reservations_never_hold_a_lock_and_refund_unused_bytes() {
        let used = Arc::new(AtomicUsize::new(0));
        let mut input = TransferBudget::reserve(&used, 3, 2);
        let mut output = TransferBudget::reserve(&used, 3, 5);
        assert_eq!(output.remaining, 1);
        output.commit(1);
        drop(output);
        input.commit(1);
        drop(input);
        assert_eq!(used.load(Ordering::Acquire), 2);
        let last = TransferBudget::reserve(&used, 3, 2);
        assert_eq!(last.remaining, 1);
        drop(last);
        assert_eq!(used.load(Ordering::Acquire), 2);
    }
}

#[cfg(test)]
mod retry_tests {
    use super::*;
    #[test]
    fn interrupted_read_rechecks_revocation_without_consuming_reserved_quota() {
        let active = AtomicBool::new(true);
        let mut calls = 0;
        let used = Arc::new(AtomicUsize::new(0));
        {
            let _budget = TransferBudget::reserve(&used, 8, 8);
            let result = retry_read(
                || {
                    if active.load(Ordering::Acquire) {
                        Ok(())
                    } else {
                        Err(IoStop::Denied)
                    }
                },
                || {
                    calls += 1;
                    active.store(false, Ordering::Release);
                    Err(std::io::ErrorKind::Interrupted.into())
                },
            );
            assert_eq!(result, Err(IoStop::Denied));
            assert_eq!(calls, 1);
        }
        assert_eq!(used.load(Ordering::Acquire), 0);
    }
}
