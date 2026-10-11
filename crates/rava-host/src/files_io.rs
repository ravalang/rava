//! File adapters for the shared byte-resource protocol (Design 124).
use super::*;
use crate::{
    extensions::{CloseFailure, Commitment, ResourceDriver, ResourceRef, Settlement, TaskId},
    files::{Budget, Failure},
    io::{ByteDriver, DomainValue, FlushStop, IoStop, ReadStop, Waiting, WriteStop},
};
use std::io::Read;

enum Input {
    File(Option<std::fs::File>),
    Memory { bytes: Arc<Vec<u8>>, offset: usize },
}
struct Reader {
    input: Input,
    maximum: usize,
    /// A launch policy's read total: bytes spent by the grant lineage, and the total.
    ledger: Option<(Arc<Mutex<u64>>, u64)>,
    consumed: usize,
    chunk: usize,
    ended: bool,
    fault: Option<Fault>,
    cleanup: Option<crate::process_guard::Ticket>,
}
fn closed() -> std::result::Result<Settlement, CloseFailure> {
    Ok(Settlement {
        commitment: Commitment::Committed,
        detail: "closed".into(),
    })
}
fn permitted(waiting: &Waiting<'_>) -> std::result::Result<(), IoStop> {
    if waiting.cancellation.is_cancelled() {
        return Err(IoStop::Cancelled);
    }
    if waiting.wait != EffectiveWait::Unbounded {
        return Err(IoStop::UnsupportedWait);
    }
    Ok(())
}
impl Reader {
    fn settle(&mut self) -> std::result::Result<(), ()> {
        if let Some(ticket) = &self.cleanup {
            ticket.cancel();
        }
        let result = if let Input::File(file) = &mut self.input {
            file.take()
                .map(unix::close)
                .transpose()
                .map(|_| ())
                .map_err(|_| ())
        } else {
            Ok(())
        };
        if let Some(ticket) = self.cleanup.take() {
            ticket.settle();
        }
        result
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.settle();
    }
}
impl ResourceDriver for Reader {
    fn close(&mut self) -> std::result::Result<Settlement, CloseFailure> {
        let result = self.settle();
        if result.is_err() || self.fault == Some(Fault::Close) {
            return Err(CloseFailure {
                commitment: Commitment::Committed,
                reason: "file-close",
            });
        }
        closed()
    }
    fn close_reason(&self, failure: &CloseFailure) -> DomainValue {
        DomainValue::FileClose(failure.reason)
    }
    fn cancel(&mut self) {}
    fn release(&mut self) {
        let _ = self.settle();
    }
    fn bytes(&mut self) -> Option<&mut dyn ByteDriver> {
        Some(self)
    }
}
impl ByteDriver for Reader {
    fn read_bound(&self) -> usize {
        self.chunk
    }
    fn read(
        &mut self,
        maximum: usize,
        waiting: &Waiting<'_>,
    ) -> std::result::Result<Option<Vec<u8>>, ReadStop> {
        let stopped = |reason| ReadStop {
            reason,
            content: Vec::new(),
        };
        permitted(waiting).map_err(stopped)?;
        if self.ended {
            return Ok(None);
        }
        if let Some(Fault::ReadAfter(limit)) = self.fault
            && self.consumed >= limit
        {
            return Err(stopped(IoStop::Domain(DomainValue::FileRead(
                ReadIssue::Interrupted(Vec::new()),
            ))));
        }
        // The read total is reserved before reading; what this read does not deliver is
        // returned afterwards, so concurrent streams of one grant cannot overspend it.
        let per_stream = self.maximum.saturating_sub(self.consumed);
        let (available, reserved) = match &self.ledger {
            Some((spent, total)) => {
                let mut spent = spent.lock().map_err(|_| {
                    stopped(IoStop::Domain(DomainValue::FileRead(ReadIssue::Other(
                        "quota-lock",
                    ))))
                })?;
                let available = usize::try_from(total.saturating_sub(*spent)).unwrap_or(usize::MAX);
                let reserved = maximum.min(per_stream).min(available);
                *spent = spent.saturating_add(reserved as u64);
                (available, reserved)
            }
            None => (usize::MAX, 0),
        };
        let refund = |ledger: &Option<(Arc<Mutex<u64>>, u64)>, unused: usize| {
            if let Some((spent, _)) = ledger
                && let Ok(mut spent) = spent.lock()
            {
                *spent = spent.saturating_sub(unused as u64);
            }
        };
        let remaining = per_stream.min(available);
        let mut length = maximum.min(remaining.saturating_add(1));
        if let Some(Fault::ReadAfter(limit)) = self.fault {
            length = length.min(limit - self.consumed);
        }
        let mut bytes = Vec::new();
        if bytes.try_reserve_exact(length).is_err() {
            refund(&self.ledger, reserved);
            return Err(stopped(IoStop::Domain(DomainValue::FileRead(
                ReadIssue::TooLarge,
            ))));
        }
        bytes.resize(length, 0);
        let count = match &mut self.input {
            Input::File(Some(file)) => file.read(&mut bytes),
            Input::File(None) => return Err(stopped(IoStop::Closed)),
            Input::Memory {
                bytes: source,
                offset,
            } => {
                let count = length.min(source.len().saturating_sub(*offset));
                bytes[..count].copy_from_slice(&source[*offset..*offset + count]);
                *offset += count;
                Ok(count)
            }
        }
        .map_err(|_| {
            stopped(IoStop::Domain(DomainValue::FileRead(
                ReadIssue::Interrupted(Vec::new()),
            )))
        });
        let count = match count {
            Ok(count) => count,
            Err(stop) => {
                refund(&self.ledger, reserved);
                return Err(stop);
            }
        };
        refund(&self.ledger, reserved.saturating_sub(count.min(remaining)));
        bytes.truncate(count);
        self.consumed += count;
        if count > remaining {
            bytes.truncate(remaining);
            return Err(ReadStop {
                reason: IoStop::Domain(DomainValue::FileRead(ReadIssue::TooLarge)),
                content: bytes,
            });
        }
        if waiting.cancellation.is_cancelled() {
            return Err(ReadStop {
                reason: IoStop::Cancelled,
                content: bytes,
            });
        }
        if count == 0 {
            self.ended = true;
            Ok(None)
        } else {
            Ok(Some(bytes))
        }
    }
    fn write(&mut self, _: &[u8], _: &Waiting<'_>) -> std::result::Result<(), WriteStop> {
        Err(WriteStop {
            reason: IoStop::Closed,
            accepted: 0,
            uncertain: 0,
        })
    }
    fn flush(&mut self, _: &Waiting<'_>) -> std::result::Result<DomainValue, FlushStop> {
        Err(FlushStop {
            reason: IoStop::Closed,
            completed: None,
        })
    }
}
impl Host {
    pub fn open_file_reader(
        &mut self,
        grant: Grant,
        path: &str,
        task: TaskId,
        b: &mut Budget<'_>,
    ) -> files::Result<std::result::Result<ResourceRef, ReadIssue>> {
        if self.entry(grant, Kind::FileRead).is_err() {
            return Ok(Err(ReadIssue::Denied));
        }
        let file_policy = self.file_policy(grant, Kind::FileRead)?;
        // An exact-file grant names its file by the root path.
        let exact_root = path.is_empty() && file_policy.scope == files::Scope::Exact;
        if !exact_root && (files::path(path).is_err() || path.is_empty()) {
            return Ok(Err(ReadIssue::InvalidPath));
        }
        let scoped = match self.scoped_path(grant, Kind::FileRead, files::Actions::READ, path) {
            Ok(scoped) => scoped,
            Err(_) => return Ok(Err(ReadIssue::Denied)),
        };
        let path = scoped.as_str();
        let allowance = match self.read_allowance(grant) {
            Ok(allowance) => allowance,
            Err(issue) => return Ok(Err(issue)),
        };
        b.hold(
            4096usize
                .checked_add(path.len().checked_mul(3).ok_or(Failure::Allocation)?)
                .ok_or(Failure::Allocation)?,
        )?;
        if let Storage::Memory(_, root) = &self
            .entry(grant, Kind::FileRead)
            .map_err(|_| files::Issue::Denied)?
            .storage
        {
            let root = root
                .lock()
                .map_err(|_| files::Issue::Other("memory-root-lock"))?;
            let size = root
                .as_ref()
                .ok_or(files::Issue::Missing)?
                .as_os_str()
                .len();
            b.hold(size.checked_mul(3).ok_or(Failure::Allocation)?)?;
        }
        b.active = self.file_active(grant, Kind::FileRead)?;
        b.visit(path.len() + 1)?;
        let table_grant = self.file_table_grant(grant, Kind::FileRead)?;
        let reservation = self
            .table()
            .map_err(|_| Failure::GuardUnavailable)?
            .reserve_resource(table_grant, "Rava.IO.Reader", task, b)?;
        let policy = self.io_work().ok_or(Failure::GuardUnavailable)?;
        let cleanup = policy
            .process_guard
            .reserve(policy.cleanup_grace)
            .map_err(|_| Failure::GuardUnavailable)?;
        let ticket = self
            .io_ticket(EffectiveWait::Unbounded, b.cancellation)
            .map_err(|_| Failure::GuardUnavailable)?;
        let result = (|| -> files::Result<std::result::Result<_, ReadIssue>> {
            let maximum_directions = self
                .io_work()
                .ok_or(Failure::GuardUnavailable)?
                .io_directions_per_task;
            let permit = self
                .table()
                .map_err(|_| Failure::GuardUnavailable)?
                .reserve_direction(task, maximum_directions, b)?;
            let opened = (|| {
                let entry = self
                    .entry(grant, Kind::FileRead)
                    .map_err(|_| ReadIssue::Denied)?;
                // Legacy grants bound each stream; launch policies bound only the total.
                let maximum = if file_policy.bounded_streams {
                    entry.request.maximum
                } else {
                    usize::MAX
                };
                let maximum = maximum.min(allowance);
                let input = match &entry.storage {
                    Storage::Real(root) => {
                        Input::File(Some(unix::open_stream(root, path, maximum)?))
                    }
                    Storage::Memory(files, root) => {
                        let nodes = self
                            .file_nodes
                            .lock()
                            .map_err(|_| ReadIssue::Other("memory-lock"))?;
                        let root = files_memory::current(root).map_err(|_| ReadIssue::Missing)?;
                        let files = files.lock().map_err(|_| ReadIssue::Other("memory-lock"))?;
                        files_memory::parents(&files, &nodes, &root, path)
                            .map_err(|_| ReadIssue::Denied)?;
                        let bytes = files.get(&root.join(path)).ok_or(ReadIssue::Missing)?;
                        if bytes.len() > maximum {
                            return Err(ReadIssue::TooLarge);
                        }
                        Input::Memory {
                            bytes: bytes.clone(),
                            offset: 0,
                        }
                    }
                    Storage::None => return Err(ReadIssue::Denied),
                };
                Ok((input, maximum))
            })();
            Ok(opened.map(|(input, maximum)| (input, maximum, permit)))
        })();
        if let Some(ticket) = ticket {
            ticket.settle();
        }
        let (input, maximum, permit) = match result? {
            Ok(value) => value,
            Err(issue) => return Ok(Err(issue)),
        };
        let chunk = self
            .io_work()
            .ok_or(Failure::GuardUnavailable)?
            .call_buffer_bytes;
        let fault = if matches!(self.fault, Some(Fault::ReadAfter(_) | Fault::Close)) {
            self.fault.take()
        } else {
            None
        };
        let ledger = match (file_policy.read_total, self.entry(grant, Kind::FileRead)) {
            (Some(total), Ok(entry)) => Some((entry.read.clone(), total)),
            _ => None,
        };
        let mut driver = Some(Box::new(Reader {
            input,
            maximum,
            ledger,
            consumed: 0,
            chunk,
            ended: false,
            fault,
            cleanup: Some(cleanup),
        }) as Box<dyn ResourceDriver>);
        b.visit(0)?;
        let result = {
            let mut table = self.table().map_err(|_| Failure::GuardUnavailable)?;
            let result = table.publish_reserved(reservation, task, b.bytes as u64, &mut driver);
            drop(permit);
            result
        };
        if let Some(mut driver) = driver {
            driver.release();
        }
        match result {
            Ok(token) => Ok(Ok(token)),
            _ => Ok(Err(ReadIssue::Denied)),
        }
    }
}

enum Output {
    Real(crate::files_stage::Stage),
    Memory {
        files: MemoryFiles,
        nodes: crate::files_memory::Nodes,
        parent: crate::files_memory::Root,
        name: String,
        staged: Vec<u8>,
        published: bool,
    },
}
impl Output {
    fn write(&mut self, bytes: &[u8], offset: usize) -> std::io::Result<usize> {
        match self {
            Self::Real(stage) => stage.write(bytes, offset),
            Self::Memory { staged, .. } => {
                // The stage grows by chunks; the writer's allowance bounds what it accepts.
                if staged.try_reserve(bytes.len()).is_err() {
                    return Err(std::io::Error::from_raw_os_error(libc::ENOMEM));
                }
                staged.extend_from_slice(bytes);
                Ok(bytes.len())
            }
        }
    }
    fn publish(
        &mut self,
        count: usize,
        hash: &str,
        waiting: &Waiting<'_>,
        active: &[Arc<AtomicBool>],
    ) -> std::result::Result<(), WriteIssue> {
        match self {
            Self::Real(stage) => stage.publish(count, hash, waiting.cancellation, active),
            Self::Memory {
                files,
                nodes,
                parent,
                name,
                staged,
                published,
            } => {
                let nodes = nodes.lock().map_err(|_| WriteIssue::Other("memory-lock"))?;
                let root = crate::files_memory::current(parent).map_err(|_| WriteIssue::Denied)?;
                let at = root.join(name);
                let mut files = files.lock().map_err(|_| WriteIssue::Other("memory-lock"))?;
                if nodes.contains_key(&at) || files.contains_key(&at) {
                    return Err(WriteIssue::AlreadyExists);
                }
                if waiting.cancellation.is_cancelled() {
                    return Err(WriteIssue::Interrupted(WriteState::NoWrite));
                }
                if active.iter().any(|flag| !flag.load(Ordering::Acquire)) {
                    return Err(WriteIssue::Denied);
                }
                files.insert(at, Arc::new(std::mem::take(staged)));
                *published = true;
                Ok(())
            }
        }
    }
    fn sync_file(&self) -> std::result::Result<(), WriteIssue> {
        match self {
            Self::Real(stage) => stage.sync_file(),
            _ => Ok(()),
        }
    }
    fn sync_parent(&self) -> std::result::Result<(), WriteIssue> {
        match self {
            Self::Real(stage) => stage.sync_parent(),
            _ => Ok(()),
        }
    }
    fn close(&mut self) -> std::result::Result<(), ()> {
        match self {
            Self::Real(stage) => stage.close(),
            Self::Memory { staged, .. } => {
                *staged = Vec::new();
                Ok(())
            }
        }
    }
}
struct Writer {
    output: Output,
    leases: crate::files_lease::Shared,
    lease: Option<Arc<crate::files_lease::Lease>>,
    active: Vec<Arc<AtomicBool>>,
    quota: Arc<Mutex<usize>>,
    maximum: usize,
    chunk: usize,
    count: usize,
    digest: Sha256,
    path: String,
    persistence: Persistence,
    receipt: Option<Receipt>,
    settled: bool,
    fault: Option<Fault>,
    cleanup: Option<crate::process_guard::Ticket>,
}
fn write_reason(issue: WriteIssue) -> IoStop {
    IoStop::Domain(DomainValue::FileWrite(issue))
}
impl Writer {
    fn settle(&mut self) -> std::result::Result<(), ()> {
        if self.settled {
            return Ok(());
        }
        if let Some(ticket) = &self.cleanup {
            ticket.cancel();
        }
        let _namespace = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        let result = self.output.close();
        self.lease.take();
        self.settled = true;
        if let Some(ticket) = self.cleanup.take() {
            ticket.settle();
        }
        result
    }
    fn active(&self) -> bool {
        self.active.iter().all(|flag| flag.load(Ordering::Acquire))
    }
    fn completed(&self) -> Option<DomainValue> {
        self.receipt
            .clone()
            .map(|receipt| DomainValue::FileReceipt(Box::new(receipt)))
    }
}
impl ResourceDriver for Writer {
    fn close(&mut self) -> std::result::Result<Settlement, CloseFailure> {
        let unflushed = self.count > 0 && self.receipt.is_none();
        let result = self.settle();
        if result.is_err() || self.fault == Some(Fault::Close) || unflushed {
            Err(CloseFailure {
                commitment: if self.receipt.is_some() {
                    Commitment::Committed
                } else {
                    Commitment::NotCommitted
                },
                reason: if unflushed { "unflushed" } else { "file-close" },
            })
        } else {
            closed()
        }
    }
    fn close_reason(&self, failure: &CloseFailure) -> DomainValue {
        DomainValue::FileClose(failure.reason)
    }
    fn cancel(&mut self) {}
    fn release(&mut self) {
        let _ = self.settle();
    }
    fn bytes(&mut self) -> Option<&mut dyn ByteDriver> {
        Some(self)
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.settle();
    }
}
impl ByteDriver for Writer {
    fn read_bound(&self) -> usize {
        0
    }
    fn read(
        &mut self,
        _: usize,
        _: &Waiting<'_>,
    ) -> std::result::Result<Option<Vec<u8>>, ReadStop> {
        Err(ReadStop {
            reason: IoStop::Closed,
            content: Vec::new(),
        })
    }
    fn write(
        &mut self,
        content: &[u8],
        waiting: &Waiting<'_>,
    ) -> std::result::Result<(), WriteStop> {
        let stop = |reason, accepted| WriteStop {
            reason,
            accepted,
            uncertain: 0,
        };
        permitted(waiting).map_err(|reason| stop(reason, 0))?;
        if self.receipt.is_some() || self.settled {
            return Err(stop(IoStop::Closed, 0));
        }
        let mut quota = self
            .quota
            .lock()
            .map_err(|_| stop(write_reason(WriteIssue::Other("quota-lock")), 0))?;
        if !self.active() {
            return Err(stop(IoStop::Denied, 0));
        }
        let mut accepted = 0;
        let allowed = self.maximum.saturating_sub(*quota).min(content.len());
        while accepted < allowed {
            if waiting.cancellation.is_cancelled() {
                return Err(stop(IoStop::Cancelled, accepted));
            }
            if !self.active() {
                return Err(stop(IoStop::Denied, accepted));
            }
            let mut length = self.chunk.min(allowed - accepted);
            if let Some(Fault::WriteAfter(limit)) = self.fault {
                length = length.min(limit.saturating_sub(self.count));
                if length == 0 {
                    return Err(stop(
                        write_reason(WriteIssue::Interrupted(WriteState::NoWrite)),
                        accepted,
                    ));
                }
            }
            let n = self
                .output
                .write(&content[accepted..accepted + length], self.count)
                .map_err(|_| {
                    stop(
                        write_reason(WriteIssue::Interrupted(WriteState::NoWrite)),
                        accepted,
                    )
                })?;
            if n == 0 {
                return Err(stop(
                    write_reason(WriteIssue::Interrupted(WriteState::NoWrite)),
                    accepted,
                ));
            }
            self.digest.update(&content[accepted..accepted + n]);
            self.count += n;
            *quota += n;
            accepted += n;
        }
        if waiting.cancellation.is_cancelled() {
            return Err(stop(IoStop::Cancelled, accepted));
        }
        if !self.active() {
            return Err(stop(IoStop::Denied, accepted));
        }
        if accepted < content.len() {
            return Err(stop(write_reason(WriteIssue::TooLarge), accepted));
        }
        Ok(())
    }
    fn flush(&mut self, waiting: &Waiting<'_>) -> std::result::Result<DomainValue, FlushStop> {
        permitted(waiting).map_err(|reason| FlushStop {
            reason,
            completed: self.completed(),
        })?;
        if self.settled {
            return Err(FlushStop {
                reason: IoStop::Closed,
                completed: self.completed(),
            });
        }
        if !self.active() {
            return Err(FlushStop {
                reason: IoStop::Denied,
                completed: self.completed(),
            });
        }
        #[cfg(test)]
        tests::before_namespace_lock();
        let _namespace = self.leases.lock().map_err(|_| FlushStop {
            reason: write_reason(WriteIssue::Other("namespace-lock")),
            completed: self.completed(),
        })?;
        permitted(waiting).map_err(|reason| FlushStop {
            reason,
            completed: self.completed(),
        })?;
        if !self.active() {
            return Err(FlushStop {
                reason: IoStop::Denied,
                completed: self.completed(),
            });
        }
        if self.receipt.is_none() {
            let receipt = Receipt {
                path: self.path.clone(),
                byte_count: self.count,
                content_hash: format!("{:x}", self.digest.clone().finalize()),
                persistence: Persistence::Written,
                atomic: true,
            };
            if self.persistence == Persistence::Durable {
                if self.fault == Some(Fault::SyncFile) {
                    self.fault = None;
                    return Err(FlushStop {
                        reason: write_reason(WriteIssue::UnsupportedGuarantee),
                        completed: None,
                    });
                }
                self.output.sync_file().map_err(|issue| FlushStop {
                    reason: write_reason(issue),
                    completed: None,
                })?;
            }
            if self.fault == Some(Fault::BeforePublish) {
                self.fault = None;
                return Err(FlushStop {
                    reason: write_reason(WriteIssue::Interrupted(WriteState::NoWrite)),
                    completed: None,
                });
            }
            self.output
                .publish(self.count, &receipt.content_hash, waiting, &self.active)
                .map_err(|issue| FlushStop {
                    reason: write_reason(issue),
                    completed: None,
                })?;
            self.receipt = Some(receipt);
            if self.fault == Some(Fault::AfterPublish) {
                self.fault = None;
                return Err(FlushStop {
                    reason: write_reason(WriteIssue::Other("post-publication")),
                    completed: self.completed(),
                });
            }
        }
        if self.persistence == Persistence::Durable
            && self.receipt.as_ref().unwrap().persistence != Persistence::Durable
        {
            if self.fault == Some(Fault::SyncDirectory) {
                self.fault = None;
                return Err(FlushStop {
                    reason: write_reason(WriteIssue::UnsupportedGuarantee),
                    completed: self.completed(),
                });
            }
            self.output.sync_parent().map_err(|issue| FlushStop {
                reason: write_reason(issue),
                completed: self.completed(),
            })?;
            self.receipt.as_mut().unwrap().persistence = Persistence::Durable;
        }
        Ok(self.completed().unwrap())
    }
}
impl Host {
    pub fn open_file_writer(
        &mut self,
        grant: Grant,
        path: &str,
        task: TaskId,
        b: &mut Budget<'_>,
    ) -> files::Result<std::result::Result<ResourceRef, WriteIssue>> {
        if self.entry(grant, Kind::FileWrite).is_err() {
            return Ok(Err(WriteIssue::Denied));
        }
        let file_policy = self.file_policy(grant, Kind::FileWrite)?;
        // An exact-file grant names its file by the root path.
        let exact_root = path.is_empty() && file_policy.scope == files::Scope::Exact;
        if !exact_root && (files::path(path).is_err() || path.is_empty()) {
            return Ok(Err(WriteIssue::Denied));
        }
        let scoped = match self.scoped_path(grant, Kind::FileWrite, files::Actions::CREATE, path) {
            Ok(scoped) => scoped,
            Err(_) => return Ok(Err(WriteIssue::Denied)),
        };
        let path = scoped.as_str();
        b.hold(
            16_384usize
                .checked_add(path.len().checked_mul(8).ok_or(Failure::Allocation)?)
                .ok_or(Failure::Allocation)?,
        )?;
        b.active = self.file_active(grant, Kind::FileWrite)?;
        b.visit(path.len() + 1)?;
        let table_grant = self.file_table_grant(grant, Kind::FileWrite)?;
        let reservation = self
            .table()
            .map_err(|_| Failure::GuardUnavailable)?
            .reserve_resource(table_grant, "Rava.IO.Writer", task, b)?;
        let policy = self.io_work().ok_or(Failure::GuardUnavailable)?;
        let chunk = policy.call_buffer_bytes;
        let cleanup = policy
            .process_guard
            .reserve(policy.cleanup_grace)
            .map_err(|_| Failure::GuardUnavailable)?;
        let ticket = self
            .io_ticket(EffectiveWait::Unbounded, b.cancellation)
            .map_err(|_| Failure::GuardUnavailable)?;
        let result = (|| -> files::Result<std::result::Result<(Writer, extensions::DirectionPermit), WriteIssue>> {
            let maximum_directions = self.io_work().ok_or(Failure::GuardUnavailable)?.io_directions_per_task;
            let permit = self.table().map_err(|_| Failure::GuardUnavailable)?.reserve_direction(task, maximum_directions, b)?;
            #[cfg(test)]
            tests::after_direction_reservation();
            let entry = self
                .entry(grant, Kind::FileWrite)
                .map_err(|_| files::Issue::Denied)?;
            let mut leases = self
                .file_leases
                .lock()
                .map_err(|_| files::Issue::Other("namespace-lock"))?;
            leases.check(&entry.storage, path, None, b)?;
            let (output, lease) = match &entry.storage {
                Storage::Real(root) => {
                    let stage = match crate::files_stage::Stage::create(root, path) {
                        Ok(stage) => stage,
                        Err(issue) => return Ok(Err(issue)),
                    };
                    let protected = crate::files_lease::real_protection(
                        &stage.parent,
                        stage.file.as_ref().unwrap(),
                        b,
                    )?;
                    let lease = leases.admit(protected, b)?;
                    (Output::Real(stage), lease)
                }
                Storage::Memory(files, root) => {
                    use std::os::unix::ffi::{OsStrExt, OsStringExt};
                    let mut nodes = self
                        .file_nodes
                        .lock()
                        .map_err(|_| files::Issue::Other("memory-lock"))?;
                    let (prefix, name) = path.rsplit_once('/').unwrap_or(("", path));
                    let size = root
                        .lock()
                        .map_err(|_| files::Issue::Other("memory-root-lock"))?
                        .as_ref()
                        .ok_or(files::Issue::Missing)?
                        .as_os_str()
                        .len();
                    b.hold(
                        size.checked_add(path.len())
                            .and_then(|n| n.checked_mul(4))
                            .ok_or(Failure::Allocation)?,
                    )?;
                    let parent =
                        crate::files_memory::capture_root(&mut nodes, files, root, prefix)?;
                    let absolute = crate::files_memory::current(&parent)?.join(name);
                    if nodes.contains_key(&absolute)
                        || files
                            .lock()
                            .map_err(|_| files::Issue::Other("memory-lock"))?
                            .contains_key(&absolute)
                    {
                        return Ok(Err(WriteIssue::AlreadyExists));
                    }
                    let parent_path = absolute.parent().ok_or(files::Issue::Denied)?;
                    // The memory adapter's stage is private to its owner; only its
                    // containing namespace needs an ownership lease.
                    let copied = PathBuf::from(std::ffi::OsString::from_vec(
                        b.copy(parent_path.as_os_str().as_bytes())?,
                    ));
                    let protected = crate::files_lease::memory_protection(&copied, b)?;
                    let initial = entry.request.maximum.min(chunk);
                    b.hold(initial)?;
                    let mut staged = Vec::new();
                    staged
                        .try_reserve_exact(initial)
                        .map_err(|_| Failure::Allocation)?;
                    let lease = leases.admit(protected, b)?;
                    (
                        Output::Memory {
                            files: files.clone(),
                            nodes: self.file_nodes.clone(),
                            parent,
                            name: name.into(),
                            staged,
                            published: false,
                        },
                        lease,
                    )
                }
                Storage::None => return Ok(Err(WriteIssue::Denied)),
            };
            Ok(Ok((Writer {
                output,
                leases: self.file_leases.clone(),
                lease: Some(lease),
                active: b.active.clone(),
                quota: entry.written.clone(),
                maximum: entry.request.maximum,
                chunk,
                count: 0,
                digest: Sha256::new(),
                path: path.into(),
                persistence: entry.request.persistence,
                receipt: None,
                settled: false,
                fault: None,
                cleanup: Some(cleanup),
            }, permit)))
        })();
        if let Some(ticket) = ticket {
            ticket.settle();
        }
        let (mut writer, permit) = match result? {
            Ok(writer) => writer,
            Err(issue) => return Ok(Err(issue)),
        };
        b.visit(0)?;
        writer.fault = if matches!(
            self.fault,
            Some(
                Fault::WriteAfter(_)
                    | Fault::BeforePublish
                    | Fault::AfterPublish
                    | Fault::SyncFile
                    | Fault::SyncDirectory
                    | Fault::Close
            )
        ) {
            self.fault.take()
        } else {
            None
        };
        let mut driver = Some(Box::new(writer) as Box<dyn ResourceDriver>);
        let result = {
            let mut table = self.table().map_err(|_| Failure::GuardUnavailable)?;
            let result = table.publish_reserved(reservation, task, b.bytes as u64, &mut driver);
            drop(permit);
            result
        };
        if let Some(mut driver) = driver {
            driver.release();
        }
        match result {
            Ok(token) => Ok(Ok(token)),
            _ => Ok(Err(WriteIssue::Denied)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, sync::mpsc};
    thread_local! { static BEFORE_NAMESPACE: RefCell<Option<mpsc::SyncSender<()>>> = const { RefCell::new(None) }; }
    pub(super) fn before_namespace_lock() {
        BEFORE_NAMESPACE.with(|slot| {
            if let Some(entered) = slot.borrow_mut().take() {
                entered.send(()).unwrap();
            }
        });
    }
    thread_local! { static AFTER_DIRECTION: RefCell<Option<(mpsc::SyncSender<()>, mpsc::Receiver<()>)>> = const { RefCell::new(None) }; }
    pub(super) fn after_direction_reservation() {
        AFTER_DIRECTION.with(|slot| {
            if let Some((entered, release)) = slot.borrow_mut().take() {
                entered.send(()).unwrap();
                release.recv().unwrap();
            }
        });
    }
    #[test]
    fn pending_file_open_already_occupies_the_test_adapter_direction_limit() {
        let mut host = Host::memory();
        let mut policy = IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap();
        policy.io_directions_per_task = 1;
        host.install_io_work(policy).unwrap();
        host.install_test_io().unwrap();
        let grant = host
            .grant(Request {
                file_policy: None,
                provider: None,
                name: "writer".into(),
                kind: Kind::FileWrite,
                root: None,
                maximum: 64,
                persistence: Persistence::Written,
            })
            .unwrap();
        let mut child = host.fork_task().unwrap();
        let (entered, ready) = mpsc::sync_channel(0);
        let (release, resume) = mpsc::sync_channel(0);
        let opener = std::thread::spawn(move || {
            AFTER_DIRECTION.with(|slot| *slot.borrow_mut() = Some((entered, resume)));
            child.open_file_writer(
                grant,
                "file",
                1,
                &mut budget(&transport::Cancellation::default()),
            )
        });
        ready
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let refused = host.memory_reader(1, vec![], 1, None).is_err();
        release.send(()).unwrap();
        let token = opener.join().unwrap().unwrap().unwrap();
        assert!(refused);
        host.close_resource(token, 1).unwrap().unwrap();
        let token = host.memory_reader(1, vec![], 1, None).unwrap();
        host.close_resource(token, 1).unwrap().unwrap();
    }
    fn budget(c: &transport::Cancellation) -> Budget<'_> {
        Budget {
            maximum_entries: 1024,
            maximum_bytes: 1 << 20,
            maximum_steps: 1_000_000,
            entries: 0,
            bytes: 0,
            retained_metadata: 0,
            steps: 0,
            cancellation: c,
            active: Vec::new(),
        }
    }
    #[test]
    fn queued_flush_rechecks_cancellation_and_revocation_before_publication_or_durability() {
        for revoked in [false, true] {
            for published in [false, true] {
                let mut host = Host::memory();
                host.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
                    .unwrap();
                let grant = host
                    .grant(Request {
                        file_policy: None,
                        provider: None,
                        name: "writer".into(),
                        kind: Kind::FileWrite,
                        root: None,
                        maximum: 64,
                        persistence: Persistence::Durable,
                    })
                    .unwrap();
                if published {
                    host.inject(Fault::SyncDirectory).unwrap();
                }
                let cancellation = transport::Cancellation::default();
                let token = host
                    .open_file_writer(grant, "file", 1, &mut budget(&cancellation))
                    .unwrap()
                    .unwrap();
                host.write_bytes(
                    token,
                    1,
                    b"data",
                    Ok(EffectiveWait::Unbounded),
                    &cancellation,
                )
                .unwrap()
                .unwrap();
                if published {
                    assert!(
                        host.flush_writer(token, 1, Ok(EffectiveWait::Unbounded), &cancellation)
                            .unwrap()
                            .unwrap_err()
                            .completed
                            .is_some()
                    );
                }
                let leases = host.file_leases.clone();
                let held = leases.lock().unwrap();
                let worker = host.fork_task().unwrap();
                let cancel = cancellation.clone();
                let (entered, ready) = mpsc::sync_channel(0);
                let flushing = std::thread::spawn(move || {
                    BEFORE_NAMESPACE.with(|slot| *slot.borrow_mut() = Some(entered));
                    worker.flush_writer(token, 1, Ok(EffectiveWait::Unbounded), &cancel)
                });
                ready
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap();
                if revoked {
                    host.revoke(grant).unwrap();
                } else {
                    cancellation.cancel();
                }
                drop(held);
                let failure = flushing.join().unwrap().unwrap().unwrap_err();
                assert_eq!(
                    failure.reason,
                    if revoked {
                        IoStop::Denied
                    } else {
                        IoStop::Cancelled
                    }
                );
                assert_eq!(failure.completed.is_some(), published);
                assert_eq!(
                    host.files
                        .lock()
                        .unwrap()
                        .contains_key(&PathBuf::from("file")),
                    published
                );
                let closed = host
                    .close_resource_cancellable(token, 1, &cancellation)
                    .unwrap();
                if published {
                    assert!(closed.is_ok());
                } else {
                    assert_eq!(closed, Err(DomainValue::FileClose("unflushed")));
                }
            }
        }
    }
}
