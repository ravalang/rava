//! `Rava.IO` (Design 63, sections 1 to 4; Design 112, WP06 increments 3 and
//! 5). A Deadline is a role-40 carrier of its host's clock domain and an
//! instant in nanoseconds from the process's monotonic origin. A Reader or
//! Writer holds a handle naming a resource in this runtime's handle table;
//! the host's extension table checks its token, grant and owner task on
//! every use.
use super::*;
use num_traits::ToPrimitive;
use rava_host::extensions::ResourceRef;
use rava_host::io::{DomainValue, FlushStop, IoStop, ReadStop, WriteStop};
use rava_host::{DeadlineIssue, EffectiveWait, Kind, WaitIssue};
use std::sync::atomic::{AtomicU64, Ordering};

/// Reader and Writer handles are never reused within a process, so a stale
/// handle never names another resource.
static NEXT_IO_HANDLE: AtomicU64 = AtomicU64::new(1);
/// Each runtime owns its readers and writers as its own resource task.
static NEXT_RESOURCE_TASK: AtomicU64 = AtomicU64::new(1);

pub(super) fn next_resource_task() -> u64 {
    NEXT_RESOURCE_TASK.fetch_add(1, Ordering::Relaxed)
}

/// IOStop cases, in declaration order.
fn stop_case(stop: &IoStop) -> usize {
    match stop {
        IoStop::Domain(_) => 0,
        IoStop::WouldBlock => 1,
        IoStop::DeadlineExceeded => 2,
        IoStop::Cancelled => 3,
        IoStop::Denied => 4,
        IoStop::Closed => 5,
        IoStop::InvalidLimit => 6,
        IoStop::UnsupportedWait => 7,
    }
}

impl Runtime {
    pub(super) fn io_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::io::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|error| RuntimeError::Verification(Box::new(error)))?;
        self.tick()?;
        match code {
            143 => self.deadline_after(args, out),
            149..=154 => self.byte_operation(code, args, out),
            155..=157 => self.test_io_operation(code, args, out),
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    fn deadline_after(&mut self, args: &[(u64, u32)], out: u32) -> Result<u64, RuntimeError> {
        let ((duration, duration_kind), (clock, clock_kind)) = (args[0], args[1]);
        // A Duration is exact Nat nanoseconds; beyond u64 it is out of range,
        // which the host reports only after the grant and the clock.
        let nanoseconds = self.ri(duration, duration_kind)?.to_u64();
        let result = match self.grant_value(clock, clock_kind, Kind::Clock) {
            Ok(grant) => self.host.deadline_after(grant, nanoseconds),
            Err(_) => Err(DeadlineIssue::Denied),
        };
        match result {
            Ok(deadline) => {
                let deadline_kind = self.payload_kind(out, 0)?;
                let domain = self.allocate(BigInt::from(deadline.domain))?;
                let instant = self.allocate(BigInt::from(deadline.instant))?;
                let value = self.build_record(deadline_kind, &[domain, instant])?;
                self.tagged(out, 0, value)
            }
            Err(issue) => {
                let case = match issue {
                    DeadlineIssue::Denied => 0,
                    DeadlineIssue::Unavailable => 1,
                    DeadlineIssue::OutOfRange => 2,
                };
                let issue_kind = self.payload_kind(out, 1)?;
                let issue = self.new_variant(issue_kind, case, 0, NO_PAYLOAD)?;
                self.tagged(out, 1, issue)
            }
        }
    }

    /// The resource a Reader or Writer value names in this runtime; any other
    /// handle is an execution-boundary fault, never an IOStop.
    pub(super) fn io_resource(
        &self,
        value: u64,
        kind: u32,
    ) -> Result<(u64, ResourceRef), RuntimeError> {
        let handle = self
            .get(self.rf(value, kind, 0)?)?
            .to_u64()
            .ok_or(RuntimeError::InvalidHandle)?;
        let token = self
            .io_handles
            .get(&handle)
            .copied()
            .ok_or(RuntimeError::InvalidHandle)?;
        Ok((handle, token))
    }

    /// A new Reader or Writer value of `kind` naming `token`.
    pub(super) fn io_value(&mut self, kind: u32, token: ResourceRef) -> Result<u64, RuntimeError> {
        let handle = NEXT_IO_HANDLE.fetch_add(1, Ordering::Relaxed);
        let field = self.allocate(BigInt::from(handle))?;
        let value = self.build_record(kind, &[field])?;
        self.io_handles.insert(handle, token);
        Ok(value)
    }

    /// A source Wait as the host captures it when the operation begins; a
    /// duration beyond the host's timers is an InvalidLimit.
    pub(super) fn io_wait(
        &self,
        value: u64,
        kind: u32,
    ) -> Result<Result<EffectiveWait, WaitIssue>, RuntimeError> {
        Ok(match self.source_wait(value, kind)? {
            Some(wait) => self.host.effective_wait(wait, None),
            None => Err(WaitIssue::InvalidLimit),
        })
    }

    /// An adapter's value as the instantiated Rava type, which must be one the
    /// adapter supports.
    fn domain_value(&mut self, kind: u32, value: DomainValue) -> Result<u64, RuntimeError> {
        match (kind, value) {
            (2, DomainValue::Unit) => Ok(0),
            (4, DomainValue::Text(text)) => self.allocate_string(text),
            (kind, DomainValue::Console(issue)) => self.console_issue(kind, issue),
            (kind, DomainValue::ConsoleReceipt(n)) => self.console_receipt(kind, n),
            (kind, DomainValue::FileRead(issue)) => self.read_issue(kind, issue),
            (kind, DomainValue::FileWrite(issue)) => self.write_issue(kind, issue),
            (kind, DomainValue::FileReceipt(receipt)) => self.file_receipt(kind, *receipt),
            (kind, DomainValue::Http(issue)) => self.http_issue(kind, issue),
            (kind, DomainValue::HttpUpload(sent)) => self.http_receipt(kind, sent),
            (kind, DomainValue::FileClose(_)) => {
                if self.display_type(kind, "") != "CloseIssue" {
                    return Err(RuntimeError::InvalidKind);
                }
                self.validate_resource_shape(kind)?;
                self.named_case(kind, "Failed", 0)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    fn io_stop(&mut self, kind: u32, stop: IoStop) -> Result<u64, RuntimeError> {
        let case = stop_case(&stop);
        match stop {
            IoStop::Domain(value) => {
                let issue_kind = self.payload_kind(kind, 0)?;
                let issue = self.domain_value(issue_kind, value)?;
                self.tagged(kind, 0, issue)
            }
            _ => self.new_variant(kind, case, 0, NO_PAYLOAD),
        }
    }

    fn write_progress(
        &mut self,
        kind: u32,
        accepted: usize,
        uncertain: usize,
    ) -> Result<u64, RuntimeError> {
        let accepted = self.natural(self.field_kind(kind, 0)?, accepted)?;
        let uncertain = self.natural(self.field_kind(kind, 1)?, uncertain)?;
        self.build_record(kind, &[accepted, uncertain])
    }

    /// `Outcome of Unit because CloseFailure of (C)` for one close.
    pub(super) fn close_outcome(
        &mut self,
        kind: u32,
        result: Result<(), DomainValue>,
    ) -> Result<u64, RuntimeError> {
        match result {
            Ok(()) => self.tagged(kind, 0, 0),
            Err(reason) => {
                let failure_kind = self.payload_kind(kind, 1)?;
                let reason_kind = self.field_kind(failure_kind, 0)?;
                let reason = self.domain_value(reason_kind, reason)?;
                let failure = self.build_record(failure_kind, &[reason])?;
                self.tagged(kind, 1, failure)
            }
        }
    }

    /// Close one direction and forget its handle; the host releases it on
    /// both branches.
    pub(super) fn close_direction(
        &mut self,
        handle: u64,
        token: ResourceRef,
    ) -> Result<Result<(), DomainValue>, RuntimeError> {
        let result = self.host.close_resource_cancellable(
            token,
            self.resource_task,
            &self.task_cancellation(),
        );
        self.io_handles.remove(&handle);
        self.files_release_charge(handle);
        result.map_err(|_| RuntimeError::InvalidHandle)
    }

    fn io_publication(
        result: Result<u64, RuntimeError>,
        direction: &str,
        transferred: usize,
        uncertain: usize,
    ) -> Result<u64, RuntimeError> {
        result.map_err(|fault| {
            if transferred == 0 && uncertain == 0 { return fault; }
            RuntimeError::Host(rava_host::HostError::resource(
                "publish byte transfer result", "I/O transfer receipt",
                &format!("{direction} transferred {transferred} bytes; uncertain bytes: {uncertain}; result publication failed: {fault}"),
                "Account for the transferred prefix before retrying; consumed input cannot be read again.",
            ))
        })
    }

    /// A console or file stream operation: the generic byte operation `generic` (149–153) on a
    /// stream opened under a grant of kind `grant`. The reason types already name the domain;
    /// the stream's grant is checked as well, and a stream of another domain is a host invariant
    /// fault, never a transfer.
    pub(super) fn domain_stream(
        &mut self,
        generic: u32,
        grant: &str,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        // `write bytes` takes the content first and the writer second.
        let (value, kind) = args[usize::from(generic == 150)];
        let (_, token) = self.io_resource(value, kind)?;
        if self.host.stream_grant_kind(token) != Some(grant) {
            return Err(RuntimeError::Host(rava_host::HostError::internal(
                "check the stream's domain",
                "This operation serves another domain's streams.",
            )));
        }
        self.byte_operation(generic, args, out)
    }

    /// `read bytes`, `write bytes`, `flush writer` and the closes.
    fn byte_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let task = self.resource_task;
        match code {
            149 => {
                let [
                    (reader, reader_kind),
                    (maximum, maximum_kind),
                    (wait, wait_kind),
                ] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let (_, token) = self.io_resource(reader, reader_kind)?;
                let maximum = self.ri(maximum, maximum_kind)?.to_usize();
                let wait = self.io_wait(wait, wait_kind)?;
                let cancellation = self.task_cancellation();
                let result = self
                    .host
                    .read_bytes(token, task, maximum, wait, &cancellation)
                    .map_err(|_| RuntimeError::InvalidHandle)?;
                let consumed = match &result {
                    Ok(Some(bytes)) => bytes.len(),
                    Err(stop) => stop.content.len(),
                    Ok(None) => 0,
                };
                let published = (|| {
                    let option_kind = self.payload_kind(out, 0)?;
                    match result {
                        Ok(Some(bytes)) => {
                            let bytes_kind = self.payload_kind(option_kind, 0)?;
                            let value = self.wrapped_bytes(bytes_kind, &bytes)?;
                            let present = self.tagged(option_kind, 0, value)?;
                            self.tagged(out, 0, present)
                        }
                        Ok(None) => {
                            let absent = self.new_variant(option_kind, 1, 0, NO_PAYLOAD)?;
                            self.tagged(out, 0, absent)
                        }
                        Err(ReadStop { reason, content }) => {
                            let failure_kind = self.payload_kind(out, 1)?;
                            let stop_kind = self.field_kind(failure_kind, 0)?;
                            let bytes_kind = self.field_kind(failure_kind, 1)?;
                            let reason = self.io_stop(stop_kind, reason)?;
                            let content = self.wrapped_bytes(bytes_kind, &content)?;
                            let failure = self.build_record(failure_kind, &[reason, content])?;
                            self.tagged(out, 1, failure)
                        }
                    }
                })();
                Self::io_publication(published, "read", consumed, 0)
            }
            150 => {
                let [
                    (content, content_kind),
                    (writer, writer_kind),
                    (wait, wait_kind),
                ] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let (_, token) = self.io_resource(writer, writer_kind)?;
                let content = self.byte_data(content, content_kind)?;
                let wait = self.io_wait(wait, wait_kind)?;
                let cancellation = self.task_cancellation();
                let result = self
                    .host
                    .write_bytes(token, task, &content, wait, &cancellation)
                    .map_err(|_| RuntimeError::InvalidHandle)?;
                let (accepted, uncertain) = match &result {
                    Ok(()) => (content.len(), 0),
                    Err(stop) => (stop.accepted, stop.uncertain),
                };
                let published = (|| match result {
                    Ok(()) => {
                        let progress_kind = self.payload_kind(out, 0)?;
                        let progress = self.write_progress(progress_kind, content.len(), 0)?;
                        self.tagged(out, 0, progress)
                    }
                    Err(WriteStop {
                        reason,
                        accepted,
                        uncertain,
                    }) => {
                        let failure_kind = self.payload_kind(out, 1)?;
                        let stop_kind = self.field_kind(failure_kind, 0)?;
                        let progress_kind = self.field_kind(failure_kind, 1)?;
                        let reason = self.io_stop(stop_kind, reason)?;
                        let progress = self.write_progress(progress_kind, accepted, uncertain)?;
                        let failure = self.build_record(failure_kind, &[reason, progress])?;
                        self.tagged(out, 1, failure)
                    }
                })();
                Self::io_publication(published, "write", accepted, uncertain)
            }
            151 => {
                let [(writer, writer_kind), (wait, wait_kind)] =
                    args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let (_, token) = self.io_resource(writer, writer_kind)?;
                let wait = self.io_wait(wait, wait_kind)?;
                let cancellation = self.task_cancellation();
                let result = self
                    .host
                    .flush_writer(token, task, wait, &cancellation)
                    .map_err(|_| RuntimeError::InvalidHandle)?;
                match result {
                    Ok(receipt) => {
                        let receipt_kind = self.payload_kind(out, 0)?;
                        let receipt = self.domain_value(receipt_kind, receipt)?;
                        self.tagged(out, 0, receipt)
                    }
                    Err(FlushStop { reason, completed }) => {
                        let failure_kind = self.payload_kind(out, 1)?;
                        let stop_kind = self.field_kind(failure_kind, 0)?;
                        let option_kind = self.field_kind(failure_kind, 1)?;
                        let reason = self.io_stop(stop_kind, reason)?;
                        let completed = match completed {
                            Some(receipt) => {
                                let receipt_kind = self.payload_kind(option_kind, 0)?;
                                let receipt = self.domain_value(receipt_kind, receipt)?;
                                self.tagged(option_kind, 0, receipt)?
                            }
                            None => self.new_variant(option_kind, 1, 0, NO_PAYLOAD)?,
                        };
                        let failure = self.build_record(failure_kind, &[reason, completed])?;
                        self.tagged(out, 1, failure)
                    }
                }
            }
            152 | 153 => {
                let [(resource, kind)] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let (handle, token) = self.io_resource(resource, kind)?;
                let result = self.close_direction(handle, token)?;
                self.close_outcome(out, result)
            }
            154 => {
                let [(connection, connection_kind)] =
                    args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let reader = self.rf(connection, connection_kind, 0)?;
                let writer = self.rf(connection, connection_kind, 1)?;
                let (reader, reader_token) =
                    self.io_resource(reader, self.field_kind(connection_kind, 0)?)?;
                let (writer, writer_token) =
                    self.io_resource(writer, self.field_kind(connection_kind, 1)?)?;
                // The output closes first; its failure never skips the input.
                let output = self.close_direction(writer, writer_token);
                let input = self.close_direction(reader, reader_token);
                let (output, input) = (output?, input?);
                let input = self.close_outcome(self.field_kind(out, 0)?, input)?;
                let output = self.close_outcome(self.field_kind(out, 1)?, output)?;
                self.build_record(out, &[input, output])
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    /// The test registration's `memory reader`, `memory pipe` and `revoke
    /// memory adapters`; a host without the registration refuses them.
    fn test_io_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let task = self.resource_task;
        let count = |runtime: &Self, value: u64, kind: u32| {
            Ok::<_, RuntimeError>(runtime.ri(value, kind)?.to_usize().unwrap_or(usize::MAX))
        };
        match code {
            155 => {
                let [
                    (content, content_kind),
                    (chunk, chunk_kind),
                    (failing, failing_kind),
                ] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let content = self.byte_data(content, content_kind)?;
                let chunk = count(self, chunk, chunk_kind)?;
                let node = self.variant(failing, failing_kind)?;
                let failing = match (node.case, node.payload) {
                    (0, Some(payload)) => {
                        Some(count(self, payload, self.payload_kind(failing_kind, 0)?)?)
                    }
                    (1, None) => None,
                    _ => return Err(RuntimeError::InvalidKind),
                };
                let token = self
                    .host
                    .memory_reader(task, content, chunk, failing)
                    .map_err(RuntimeError::Host)?;
                self.io_value(out, token)
            }
            156 => {
                let [(capacity, capacity_kind), (chunk, chunk_kind)] =
                    args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let capacity = count(self, capacity, capacity_kind)?;
                let chunk = count(self, chunk, chunk_kind)?;
                let (reader, writer) = self
                    .host
                    .memory_pipe(task, capacity, chunk)
                    .map_err(RuntimeError::Host)?;
                let input = self.io_value(self.field_kind(out, 0)?, reader)?;
                let output = self.io_value(self.field_kind(out, 1)?, writer)?;
                self.build_record(out, &[input, output])
            }
            157 => {
                self.host.revoke_test_io().map_err(RuntimeError::Host)?;
                Ok(0)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}
