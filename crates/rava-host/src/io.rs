//! Readers and writers over the extension resource protocol (Design 63,
//! sections 1 to 3; Design 112, WP06 increment 5).
//!
//! A reader or writer is a resource in the host's extension table whose
//! driver also implements `ByteDriver`. The common operations check the token
//! and its grant before any driver work, then the request, then cancellation
//! and the deadline, and report exact progress: a read returns 1..maximum
//! bytes or the end of the input; a write reports its accepted prefix and
//! uncertain interval; close consumes on both branches and never flushes. No
//! release operation acquires a reader or writer; test hosts install memory
//! drivers through the test registration.
use super::*;
use crate::extensions::{
    CloseFailure, Commitment, ExtensionResources, GrantRef, Refusal, ResourceDriver, ResourceRef,
    Settlement, TaskId,
};
use crate::process_guard::Ticket;
use crate::transport::Cancellation;
use std::{
    collections::VecDeque,
    sync::{Condvar, MutexGuard},
    time::{Duration, Instant},
};

/// How long a memory wait sleeps before it observes cancellation again.
const CANCELLATION_SLICE: Duration = Duration::from_millis(20);

/// An adapter-owned value crossing to the runtime, which converts it to the
/// instantiated Rava type (R, W, F or C) when the adapter supports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DomainValue {
    Unit,
    Text(String),
    FileRead(ReadIssue),
    FileWrite(WriteIssue),
    FileReceipt(Box<Receipt>),
    FileClose(&'static str),
    Console(crate::console::Issue),
    ConsoleReceipt(usize),
    Http(crate::http_client::HttpIssue),
    /// An upload's bytes handed to the connection.
    HttpUpload(u64),
}

/// Design 63's IOStop; a domain reason carries its adapter value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IoStop {
    Domain(DomainValue),
    WouldBlock,
    DeadlineExceeded,
    Cancelled,
    Denied,
    Closed,
    InvalidLimit,
    UnsupportedWait,
}

/// A read that stopped, with the bytes it obtained first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadStop {
    pub reason: IoStop,
    pub content: Vec<u8>,
}

/// A write that stopped: its accepted prefix and uncertain interval.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteStop {
    pub reason: IoStop,
    pub accepted: usize,
    pub uncertain: usize,
}

/// A flush that stopped, with the receipt it established, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlushStop {
    pub reason: IoStop,
    pub completed: Option<DomainValue>,
}

/// What a wait may observe while a driver blocks.
pub struct Waiting<'a> {
    pub wait: EffectiveWait,
    pub cancellation: &'a Cancellation,
}

impl Waiting<'_> {
    /// Cancellation first, then an expired deadline.
    pub(crate) fn stopped(&self) -> Option<IoStop> {
        if self.cancellation.is_cancelled() {
            return Some(IoStop::Cancelled);
        }
        match self.wait {
            EffectiveWait::Until(at) if Instant::now() >= at => Some(IoStop::DeadlineExceeded),
            _ => None,
        }
    }
    pub(crate) fn slice(&self) -> Duration {
        match self.wait {
            EffectiveWait::Until(at) => at
                .saturating_duration_since(Instant::now())
                .min(CANCELLATION_SLICE),
            _ => CANCELLATION_SLICE,
        }
    }
}

/// The byte operations of a reader or writer driver.
pub trait ByteDriver {
    /// The largest `maximum` a read accepts.
    fn read_bound(&self) -> usize;
    fn read(&mut self, maximum: usize, waiting: &Waiting<'_>) -> Result<Option<Vec<u8>>, ReadStop>;
    fn write(&mut self, content: &[u8], waiting: &Waiting<'_>) -> Result<(), WriteStop>;
    fn flush(&mut self, waiting: &Waiting<'_>) -> Result<DomainValue, FlushStop>;
}

/// A resource use that cannot become a typed outcome: the token is stale,
/// foreign or held by another task. The runtime reports an execution fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoFault(pub Refusal);

/// The test registration: memory readers and writers under a test grant.
#[derive(Debug)]
pub(crate) struct TestIo {
    grant: GrantRef,
}

/// A memory reader over fixed content, returning at most `chunk` bytes a
/// call; `fail_after` injects a domain failure once that many bytes were read.
struct MemoryReader {
    content: Vec<u8>,
    position: usize,
    chunk: usize,
    fail_after: Option<usize>,
}

/// A bounded byte queue a pipe's writer fills and its reader drains.
#[derive(Default)]
struct PipeState {
    bytes: VecDeque<u8>,
    capacity: usize,
    writer_closed: bool,
    reader_closed: bool,
}

struct Pipe {
    state: Mutex<PipeState>,
    changed: Condvar,
}

struct PipeReader {
    pipe: Arc<Pipe>,
    chunk: usize,
}

struct PipeWriter {
    pipe: Arc<Pipe>,
    written: usize,
}

fn settled() -> Result<Settlement, CloseFailure> {
    Ok(Settlement {
        commitment: Commitment::Committed,
        detail: "closed".into(),
    })
}

impl ResourceDriver for MemoryReader {
    fn close(&mut self) -> Result<Settlement, CloseFailure> {
        settled()
    }
    fn cancel(&mut self) {}
    fn release(&mut self) {
        self.content.clear();
    }
    fn bytes(&mut self) -> Option<&mut dyn ByteDriver> {
        Some(self)
    }
}

impl ByteDriver for MemoryReader {
    fn read_bound(&self) -> usize {
        1024 * 1024
    }
    fn read(&mut self, maximum: usize, _: &Waiting<'_>) -> Result<Option<Vec<u8>>, ReadStop> {
        if self.position == self.content.len() {
            return Ok(None);
        }
        let mut end = (self.position + maximum.min(self.chunk)).min(self.content.len());
        if let Some(limit) = self.fail_after
            && end > limit
        {
            end = limit.max(self.position);
            let content = self.content[self.position..end].to_vec();
            self.position = end;
            return Err(ReadStop {
                reason: IoStop::Domain(DomainValue::Text("injected read failure".into())),
                content,
            });
        }
        let content = self.content[self.position..end].to_vec();
        self.position = end;
        Ok(Some(content))
    }
    fn write(&mut self, _: &[u8], _: &Waiting<'_>) -> Result<(), WriteStop> {
        Err(WriteStop {
            reason: IoStop::Closed,
            accepted: 0,
            uncertain: 0,
        })
    }
    fn flush(&mut self, _: &Waiting<'_>) -> Result<DomainValue, FlushStop> {
        Err(FlushStop {
            reason: IoStop::Closed,
            completed: None,
        })
    }
}

impl ResourceDriver for PipeReader {
    /// Closing the reader discards what is queued; later writes see Closed.
    fn close(&mut self) -> Result<Settlement, CloseFailure> {
        let mut state = self.pipe.state.lock().unwrap_or_else(|e| e.into_inner());
        state.reader_closed = true;
        state.bytes.clear();
        drop(state);
        self.pipe.changed.notify_all();
        settled()
    }
    fn cancel(&mut self) {
        self.pipe.changed.notify_all();
    }
    fn release(&mut self) {
        let mut state = self.pipe.state.lock().unwrap_or_else(|e| e.into_inner());
        state.reader_closed = true;
        state.bytes.clear();
        drop(state);
        self.pipe.changed.notify_all();
    }
    fn bytes(&mut self) -> Option<&mut dyn ByteDriver> {
        Some(self)
    }
}

impl ByteDriver for PipeReader {
    fn read_bound(&self) -> usize {
        1024 * 1024
    }
    fn read(&mut self, maximum: usize, waiting: &Waiting<'_>) -> Result<Option<Vec<u8>>, ReadStop> {
        let mut state = self.pipe.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if !state.bytes.is_empty() {
                let count = state.bytes.len().min(maximum).min(self.chunk);
                let content = state.bytes.drain(..count).collect();
                drop(state);
                self.pipe.changed.notify_all();
                return Ok(Some(content));
            }
            if state.writer_closed {
                return Ok(None);
            }
            if waiting.wait == EffectiveWait::Immediate {
                return Err(ReadStop {
                    reason: IoStop::WouldBlock,
                    content: Vec::new(),
                });
            }
            if let Some(reason) = waiting.stopped() {
                return Err(ReadStop {
                    reason,
                    content: Vec::new(),
                });
            }
            state = self
                .pipe
                .changed
                .wait_timeout(state, waiting.slice())
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
    fn write(&mut self, _: &[u8], _: &Waiting<'_>) -> Result<(), WriteStop> {
        Err(WriteStop {
            reason: IoStop::Closed,
            accepted: 0,
            uncertain: 0,
        })
    }
    fn flush(&mut self, _: &Waiting<'_>) -> Result<DomainValue, FlushStop> {
        Err(FlushStop {
            reason: IoStop::Closed,
            completed: None,
        })
    }
}

impl ResourceDriver for PipeWriter {
    /// Closing the writer ends the reader's input once it drains the queue.
    fn close(&mut self) -> Result<Settlement, CloseFailure> {
        self.pipe
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .writer_closed = true;
        self.pipe.changed.notify_all();
        settled()
    }
    fn cancel(&mut self) {
        self.pipe.changed.notify_all();
    }
    fn release(&mut self) {
        self.pipe
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .writer_closed = true;
        self.pipe.changed.notify_all();
    }
    fn bytes(&mut self) -> Option<&mut dyn ByteDriver> {
        Some(self)
    }
}

impl ByteDriver for PipeWriter {
    fn read_bound(&self) -> usize {
        0
    }
    fn read(&mut self, _: usize, _: &Waiting<'_>) -> Result<Option<Vec<u8>>, ReadStop> {
        Err(ReadStop {
            reason: IoStop::Closed,
            content: Vec::new(),
        })
    }
    fn write(&mut self, content: &[u8], waiting: &Waiting<'_>) -> Result<(), WriteStop> {
        let mut accepted = 0;
        let mut state = self.pipe.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if state.reader_closed {
                return Err(WriteStop {
                    reason: IoStop::Closed,
                    accepted,
                    uncertain: 0,
                });
            }
            let room = state.capacity.saturating_sub(state.bytes.len());
            let count = room.min(content.len() - accepted);
            state.bytes.extend(&content[accepted..accepted + count]);
            accepted += count;
            self.written += count;
            if count > 0 {
                self.pipe.changed.notify_all();
            }
            if accepted == content.len() {
                return Ok(());
            }
            let stop = if waiting.wait == EffectiveWait::Immediate {
                Some(IoStop::WouldBlock)
            } else {
                waiting.stopped()
            };
            if let Some(reason) = stop {
                return Err(WriteStop {
                    reason,
                    accepted,
                    uncertain: 0,
                });
            }
            state = self
                .pipe
                .changed
                .wait_timeout(state, waiting.slice())
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
    /// An unbuffered sink: every accepted byte is already in the pipe.
    fn flush(&mut self, _: &Waiting<'_>) -> Result<DomainValue, FlushStop> {
        Ok(DomainValue::Text(format!("{} bytes", self.written)))
    }
}

/// Validated request bounds or the stop they give.
fn admitted(
    wait: Result<EffectiveWait, WaitIssue>,
    cancellation: &Cancellation,
) -> Result<EffectiveWait, IoStop> {
    let wait = wait.map_err(|issue| match issue {
        WaitIssue::InvalidLimit => IoStop::InvalidLimit,
        WaitIssue::UnsupportedWait => IoStop::UnsupportedWait,
    })?;
    let waiting = Waiting { wait, cancellation };
    match waiting.stopped() {
        Some(stop) => Err(stop),
        None => Ok(wait),
    }
}

impl Host {
    pub(crate) fn resource_table(&self) -> Result<&Arc<Mutex<ExtensionResources>>, IoFault> {
        self.resources.as_ref().ok_or(IoFault(Refusal::UnknownKind))
    }

    /// The kind of the grant a stream was opened under, for operations that serve one domain's
    /// streams: `Console`, `FileRead` or `FileWrite`.
    pub fn stream_grant_kind(&self, token: ResourceRef) -> Option<&'static str> {
        self.table().ok()?.resource_grant_kind(token)
    }
    pub(crate) fn table(&self) -> Result<MutexGuard<'_, ExtensionResources>, IoFault> {
        Ok(self
            .resource_table()?
            .lock()
            .unwrap_or_else(|e| e.into_inner()))
    }

    /// Install the test registration: memory readers and writers under a
    /// test grant, after the I/O and work policy. Launches install it only
    /// for programs containing its operations, which only compilations that
    /// enable them produce; the drivers reach no external resource.
    pub fn install_test_io(&mut self) -> Result<(), HostError> {
        self.require_io_work("install test adapters")?;
        let grant = {
            let mut table = self
                .table()
                .map_err(|_| HostError::internal("install test adapters", "no resource table"))?;
            table
                .register_empty(&rava_source::extensions::test_io::WITH_REGISTERED)
                .map_err(|_| {
                    HostError::state(
                        "install test adapters",
                        "an extension grant already holds the resource table",
                        "Install the test registration before any extension grant.",
                    )
                })?;
            table
                .issue_grant("Rava.IO.TestAdapters")
                .map_err(|_| HostError::internal("install test adapters", "no test grant kind"))?
        };
        self.test_io = Some(Arc::new(TestIo { grant }));
        Ok(())
    }

    /// Whether the test registration is installed.
    pub fn has_test_io(&self) -> bool {
        self.test_io.is_some()
    }

    fn test_grant(&self) -> Result<GrantRef, HostError> {
        self.test_io.as_ref().map(|io| io.grant).ok_or_else(|| {
            HostError::state(
                "use test adapters",
                "this host has no test registration",
                "Test adapters run only on a test host that installed them.",
            )
        })
    }

    fn acquire(
        &self,
        kind: &str,
        task: TaskId,
        driver: Box<dyn ResourceDriver>,
    ) -> Result<ResourceRef, HostError> {
        let grant = self.test_grant()?;
        let mut table = self
            .table()
            .map_err(|_| HostError::internal("acquire test adapter", "no resource table"))?;
        let policy = self.require_io_work("acquire test adapter")?;
        let cancellation = Cancellation::default();
        let mut budget = crate::files::Budget {
            maximum_entries: usize::MAX,
            maximum_bytes: 1024 * 1024,
            maximum_steps: usize::MAX,
            entries: 0,
            bytes: 0,
            retained_metadata: 0,
            steps: 0,
            cancellation: &cancellation,
            active: Vec::new(),
        };
        let permit = table
            .reserve_direction(task, policy.io_directions_per_task, &mut budget)
            .map_err(|_| {
                HostError::state(
                    "acquire test adapter",
                    "the task's I/O direction or metadata allowance is exhausted",
                    "Close an existing direction before acquiring another.",
                )
            })?;
        let result = table.acquire(grant, kind, task, 0, move || Ok(driver));
        drop(permit);
        match result {
            Ok(Ok(token)) => Ok(token),
            _ => Err(HostError::state(
                "acquire test adapter",
                "the test registration was revoked",
                "Acquire test adapters before revoking them.",
            )),
        }
    }

    /// A memory reader over `content`, at most `chunk` bytes a call.
    pub fn memory_reader(
        &self,
        task: TaskId,
        content: Vec<u8>,
        chunk: usize,
        fail_after: Option<usize>,
    ) -> Result<ResourceRef, HostError> {
        self.acquire(
            "Rava.IO.Reader",
            task,
            Box::new(MemoryReader {
                content,
                position: 0,
                chunk: chunk.max(1),
                fail_after,
            }),
        )
    }

    /// A memory pipe: its writer fills a queue of `capacity` bytes, at least
    /// one, that its reader drains, at most `chunk` bytes a read.
    pub fn memory_pipe(
        &self,
        task: TaskId,
        capacity: usize,
        chunk: usize,
    ) -> Result<(ResourceRef, ResourceRef), HostError> {
        let pipe = Arc::new(Pipe {
            state: Mutex::new(PipeState {
                capacity: capacity.max(1),
                ..PipeState::default()
            }),
            changed: Condvar::new(),
        });
        let reader = self.acquire(
            "Rava.IO.Reader",
            task,
            Box::new(PipeReader {
                pipe: pipe.clone(),
                chunk: chunk.max(1),
            }),
        )?;
        let writer = match self.acquire(
            "Rava.IO.Writer",
            task,
            Box::new(PipeWriter { pipe, written: 0 }),
        ) {
            Ok(writer) => writer,
            Err(error) => {
                if let Ok(mut table) = self.table() {
                    let _ = table.cancel(reader, task);
                }
                return Err(error);
            }
        };
        Ok((reader, writer))
    }

    /// Revoke the test grant: later uses of its readers and writers are
    /// Denied, and closing them is still admitted.
    pub fn revoke_test_io(&self) -> Result<(), HostError> {
        let grant = self.test_grant()?;
        self.table()
            .map_err(|_| HostError::internal("revoke test adapters", "no resource table"))?
            .revoke(grant);
        Ok(())
    }

    /// Take a resource out for one call, or the stop or fault its token gives.
    fn begin(
        &self,
        token: ResourceRef,
        task: TaskId,
    ) -> Result<Result<crate::extensions::InUse, IoStop>, IoFault> {
        match self.table()?.begin_use(token, task) {
            Ok(used) => Ok(Ok(used)),
            Err(Refusal::Revoked) => Ok(Err(IoStop::Denied)),
            Err(refusal) => Err(IoFault(refusal)),
        }
    }

    fn finish(&self, used: crate::extensions::InUse) {
        if let Ok(mut table) = self.table() {
            table.end_use(used);
        }
    }

    pub(crate) fn io_ticket(
        &self,
        wait: EffectiveWait,
        cancellation: &Cancellation,
    ) -> Result<Option<Ticket>, IoFault> {
        if wait == EffectiveWait::Immediate {
            return Ok(None);
        }
        let policy = self.io_work().ok_or(IoFault(Refusal::GuardUnavailable))?;
        let ticket = policy
            .process_guard
            .reserve(policy.cleanup_grace)
            .map_err(|_| IoFault(Refusal::GuardUnavailable))?;
        if let EffectiveWait::Until(at) = wait {
            ticket.deadline(at);
        }
        ticket.observe(cancellation);
        Ok(Some(ticket))
    }

    /// `read bytes`: the token and grant, then the bounds, then cancellation
    /// and the deadline, then the driver.
    pub fn read_bytes(
        &self,
        token: ResourceRef,
        task: TaskId,
        maximum: Option<usize>,
        wait: Result<EffectiveWait, WaitIssue>,
        cancellation: &Cancellation,
    ) -> Result<Result<Option<Vec<u8>>, ReadStop>, IoFault> {
        let stop = |reason| {
            Ok(Err(ReadStop {
                reason,
                content: Vec::new(),
            }))
        };
        let mut used = match self.begin(token, task)? {
            Ok(used) => used,
            Err(reason) => return stop(reason),
        };
        let result = (|| {
            let Some(bytes) = used.driver.bytes() else {
                return stop(IoStop::Closed);
            };
            match maximum {
                Some(maximum) if maximum > 0 && maximum <= bytes.read_bound() => {}
                _ => return stop(IoStop::InvalidLimit),
            }
            let wait = match admitted(wait, cancellation) {
                Ok(wait) => wait,
                Err(reason) => return stop(reason),
            };
            let ticket = self.io_ticket(wait, cancellation)?;
            let result = bytes.read(maximum.unwrap_or(0), &Waiting { wait, cancellation });
            if let Some(ticket) = ticket {
                ticket.settle();
            }
            Ok(result)
        })();
        self.finish(used);
        result
    }

    /// `write bytes`: an empty write succeeds after the token and grant,
    /// before any wait or driver work.
    pub fn write_bytes(
        &self,
        token: ResourceRef,
        task: TaskId,
        content: &[u8],
        wait: Result<EffectiveWait, WaitIssue>,
        cancellation: &Cancellation,
    ) -> Result<Result<(), WriteStop>, IoFault> {
        let stop = |reason| {
            Ok(Err(WriteStop {
                reason,
                accepted: 0,
                uncertain: 0,
            }))
        };
        let mut used = match self.begin(token, task)? {
            Ok(used) => used,
            Err(reason) => return stop(reason),
        };
        let result = (|| {
            let Some(bytes) = used.driver.bytes() else {
                return stop(IoStop::Closed);
            };
            if content.is_empty() {
                return Ok(Ok(()));
            }
            let wait = match admitted(wait, cancellation) {
                Ok(wait) => wait,
                Err(reason) => return stop(reason),
            };
            let ticket = self.io_ticket(wait, cancellation)?;
            let result = bytes.write(content, &Waiting { wait, cancellation });
            if let Some(ticket) = ticket {
                ticket.settle();
            }
            Ok(result)
        })();
        self.finish(used);
        result
    }

    /// `flush writer`: the adapter's receipt, or the receipt it established.
    pub fn flush_writer(
        &self,
        token: ResourceRef,
        task: TaskId,
        wait: Result<EffectiveWait, WaitIssue>,
        cancellation: &Cancellation,
    ) -> Result<Result<DomainValue, FlushStop>, IoFault> {
        let stop = |reason| {
            Ok(Err(FlushStop {
                reason,
                completed: None,
            }))
        };
        let mut used = match self.begin(token, task)? {
            Ok(used) => used,
            Err(reason) => return stop(reason),
        };
        let result = (|| {
            let Some(bytes) = used.driver.bytes() else {
                return stop(IoStop::Closed);
            };
            let wait = match admitted(wait, cancellation) {
                Ok(wait) => wait,
                Err(reason) => return stop(reason),
            };
            let ticket = self.io_ticket(wait, cancellation)?;
            let result = bytes.flush(&Waiting { wait, cancellation });
            if let Some(ticket) = ticket {
                ticket.settle();
            }
            Ok(result)
        })();
        self.finish(used);
        result
    }

    /// The release trigger for a finished task: every reader and writer it
    /// still owns is cancelled and released.
    pub fn end_io_task(&self, task: TaskId) {
        if let Ok(mut table) = self.table() {
            table.end_task(task, false);
        }
    }

    /// `close reader` and `close writer`: admitted after revocation and
    /// cancellation; the resource is released on both branches.
    pub fn close_resource(
        &self,
        token: ResourceRef,
        task: TaskId,
    ) -> Result<Result<(), DomainValue>, IoFault> {
        self.close_resource_cancellable(token, task, &Cancellation::default())
    }
    pub fn close_resource_cancellable(
        &self,
        token: ResourceRef,
        task: TaskId,
        cancellation: &Cancellation,
    ) -> Result<Result<(), DomainValue>, IoFault> {
        let ticket = self.io_ticket(EffectiveWait::Unbounded, cancellation)?;
        let result = self
            .table()?
            .close_with_domain(token, task)
            .map_err(IoFault)
            .map(|result| result.map(|_| ()).map_err(|(_, value)| value));
        if let Some(ticket) = ticket {
            ticket.settle();
        }
        result
    }
}

#[cfg(test)]
mod tests;
