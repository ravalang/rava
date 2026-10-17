//! Common metered filesystem admission (Design 124).
use super::*;
use rava_host::files::{Budget, ExecutionLimit, Failure, Issue};
impl Runtime {
    pub(super) fn files_call<T>(
        &mut self,
        publication: usize,
        call: impl FnOnce(&mut rava_host::Host, &mut Budget<'_>) -> rava_host::files::Result<T>,
    ) -> Result<Result<T, Issue>, RuntimeError> {
        self.host_resource_call(publication, "filesystem", call)
    }
    pub(super) fn host_resource_call<T>(
        &mut self,
        publication: usize,
        domain: &'static str,
        call: impl FnOnce(&mut rava_host::Host, &mut Budget<'_>) -> rava_host::files::Result<T>,
    ) -> Result<Result<T, Issue>, RuntimeError> {
        self.revised_charge(0, publication)?;
        let cancellation = self.task_cancellation();
        let mut b = Budget {
            maximum_entries: usize::MAX,
            maximum_bytes: self
                .heap_budget
                .saturating_sub(self.charged_bytes)
                .saturating_sub(self.collection_temporary)
                .saturating_sub(publication),
            maximum_steps: self
                .limits
                .steps
                .unwrap_or(u64::MAX)
                .saturating_sub(self.steps)
                .try_into()
                .unwrap_or(usize::MAX),
            entries: 0,
            bytes: 0,
            retained_metadata: 0,
            steps: 0,
            cancellation: &cancellation,
            active: Vec::new(),
        };
        let result = call(&mut self.host, &mut b);
        self.steps = self
            .steps
            .checked_add(b.steps as u64)
            .ok_or(RuntimeError::budget("execution step", u64::MAX, None))?;
        let retained = b.retained_metadata.saturating_sub(self.file_table_charge);
        self.revised_charge(0, b.bytes)?;
        self.collection_temporary = self
            .collection_temporary
            .checked_add(b.bytes - retained)
            .ok_or(RuntimeError::InvalidKind)?;
        self.charged_bytes += retained;
        self.file_table_charge = self.file_table_charge.max(b.retained_metadata);
        match result {
            Ok(value) => Ok(Ok(value)),
            Err(Failure::Domain(issue)) => Ok(Err(issue)),
            Err(Failure::ExecutionProgress { fault, progress }) => {
                let resource = match fault {
                    ExecutionLimit::Allocation => "filesystem allocation budget",
                    ExecutionLimit::Steps => "execution step budget",
                    ExecutionLimit::Depth => "filesystem depth budget",
                    ExecutionLimit::GuardUnavailable => "process settlement guard",
                    ExecutionLimit::Directions => "I/O direction budget",
                };
                Err(RuntimeError::Host(rava_host::HostError::resource(
                    "change filesystem entries",
                    resource,
                    &format!(
                        "exhausted after {} completed namespace changes; last change uncertain: {}",
                        progress.completed, progress.uncertain
                    ),
                    "Inspect the completed changes before retrying with an adequate execution allowance.",
                )))
            }
            Err(failure) => Err(match failure {
                Failure::Allocation => RuntimeError::budget(
                    if domain == "console" {
                        "console bytes"
                    } else {
                        "filesystem bytes"
                    },
                    self.heap_budget as u64,
                    None,
                ),
                Failure::Steps => RuntimeError::budget(
                    "execution step",
                    self.limits.steps.unwrap_or(u64::MAX),
                    None,
                ),
                Failure::Depth => RuntimeError::budget("filesystem traversal depth", 128, None),
                Failure::GuardUnavailable => RuntimeError::budget(
                    "process settlement guard tickets",
                    rava_host::process_guard::MAX_TICKETS as u64,
                    None,
                ),
                Failure::Directions => RuntimeError::budget(
                    "I/O directions per task",
                    self.host.io_work().map_or(0, |p| p.io_directions_per_task) as u64,
                    None,
                ),
                Failure::GrantLimit { resource, limit } => {
                    RuntimeError::budget(resource, limit as u64, Some(limit as u64 + 1))
                }
                Failure::Domain(_) | Failure::ExecutionProgress { .. } => unreachable!(),
            }),
        }
    }
}

use num_traits::ToPrimitive;
use rava_host::{
    Kind, Persistence,
    files::{Actions, Change, ChangeReceipt, EntryKind, Info, Item, Narrowing},
};
impl Runtime {
    fn files_text(&mut self, value: u64) -> Result<String, RuntimeError> {
        let n = self.get_string(value)?.len();
        self.codec_work(n)?;
        self.temporary(n, 1)?;
        Ok(self.get_string(value)?.to_owned())
    }
    fn files_path(&mut self, value: u64, kind: u32) -> Result<String, RuntimeError> {
        let text = self.rf(value, kind, 0)?;
        let source = self.get_string(text)?;
        if rava_host::files::path(source).is_err() {
            return Err(RuntimeError::InvalidKind);
        }
        self.files_text(text)
    }
    pub(super) fn files_failure(&mut self, out: u32, issue: Issue) -> Result<u64, RuntimeError> {
        let kind = self.payload_kind(out, 1)?;
        let value = match issue {
            Issue::Interrupted(p) => {
                let pk = self.payload_kind(kind, 9)?;
                let count = self.natural(self.field_kind(pk, 0)?, p.completed)?;
                let progress = self.build_record(pk, &[count, u64::from(p.uncertain)])?;
                self.named_case(kind, "Interrupted", progress)?
            }
            Issue::Other(code) => self.safe_issue(kind, code)?,
            issue => self.named_case(
                kind,
                match issue {
                    Issue::Missing => "Missing",
                    Issue::Denied => "Denied",
                    Issue::AlreadyExists => "AlreadyExists",
                    Issue::NotADirectory => "NotADirectory",
                    Issue::IsADirectory => "IsADirectory",
                    Issue::NotEmpty => "NotEmpty",
                    Issue::LinkInPath => "LinkInPath",
                    Issue::TooManyEntries => "TooManyEntries",
                    Issue::UnsupportedGuarantee => "UnsupportedGuarantee",
                    Issue::InvalidSnapshot => "InvalidSnapshot",
                    _ => unreachable!(),
                },
                0,
            )?,
        };
        self.tagged(out, 1, value)
    }
    pub(super) fn files_name(&mut self, kind: u32, bytes: &[u8]) -> Result<u64, RuntimeError> {
        match std::str::from_utf8(bytes) {
            Ok(text) => {
                let value = self.allocate_string(text.into())?;
                self.tagged(kind, 0, value)
            }
            Err(_) => {
                let value = self.wrapped_bytes(self.payload_kind(kind, 1)?, bytes)?;
                self.tagged(kind, 1, value)
            }
        }
    }
    pub(super) fn files_parents(
        &mut self,
        kind: u32,
        parts: &[Vec<u8>],
    ) -> Result<u64, RuntimeError> {
        let element = self.list_shape(kind)?.1;
        let mut values = self.vector(parts.len())?;
        for part in parts {
            self.tick()?;
            values.push(self.files_name(element, part)?);
        }
        self.build_list(kind, &values)
    }
    fn files_kind(&mut self, kind: u32, value: EntryKind) -> Result<u64, RuntimeError> {
        self.named_case(
            kind,
            match value {
                EntryKind::File => "File",
                EntryKind::Directory => "Directory",
                EntryKind::Link => "Link",
                EntryKind::Other => "Other",
            },
            0,
        )
    }
    fn files_modified(&mut self, kind: u32, value: Option<i128>) -> Result<u64, RuntimeError> {
        match value {
            Some(n) => {
                let v = self.wrapped_int(self.payload_kind(kind, 0)?, BigInt::from(n))?;
                self.tagged(kind, 0, v)
            }
            None => self.tagged(kind, 1, 0),
        }
    }
    fn files_info(&mut self, kind: u32, info: &Info) -> Result<u64, RuntimeError> {
        let entry = self.files_kind(self.field_kind(kind, 0)?, info.kind)?;
        let size = self.wrapped_int(self.field_kind(kind, 1)?, BigInt::from(info.size))?;
        let modified = self.files_modified(self.field_kind(kind, 2)?, info.modified)?;
        self.build_record(kind, &[entry, size, modified])
    }
    fn files_items(
        &mut self,
        kind: u32,
        items: &[Item],
        operation: u32,
    ) -> Result<u64, RuntimeError> {
        let element = self.list_shape(kind)?.1;
        let mut values = self.vector(items.len())?;
        for item in items {
            self.tick()?;
            let row = if operation == 336 {
                let name = self.files_name(self.field_kind(element, 0)?, &item.name)?;
                let k = self.files_kind(self.field_kind(element, 1)?, item.info.kind)?;
                self.build_record(element, &[name, k])?
            } else {
                let parent = self.files_parents(self.field_kind(element, 0)?, &item.parent)?;
                let name = self.files_name(self.field_kind(element, 1)?, &item.name)?;
                let k = self.files_kind(self.field_kind(element, 2)?, item.info.kind)?;
                if operation == 337 {
                    let depth = self.natural(self.field_kind(element, 3)?, item.depth)?;
                    self.build_record(element, &[parent, name, k, depth])?
                } else {
                    let size = self
                        .wrapped_int(self.field_kind(element, 3)?, BigInt::from(item.info.size))?;
                    let modified =
                        self.files_modified(self.field_kind(element, 4)?, item.info.modified)?;
                    self.build_record(element, &[parent, name, k, size, modified])?
                }
            };
            values.push(row);
        }
        self.build_list(kind, &values)
    }
    fn files_receipt(&mut self, out: u32, receipt: ChangeReceipt) -> Result<u64, RuntimeError> {
        let kind = self.payload_kind(out, 0)?;
        let path = self.wrapped_string(self.field_kind(kind, 0)?, receipt.path)?;
        let count = self.natural(self.field_kind(kind, 1)?, receipt.entries)?;
        let persistence = self.named_case(
            self.field_kind(kind, 2)?,
            match receipt.persistence {
                Persistence::Written => "Written",
                Persistence::Durable => "Durable",
                Persistence::Accepted => return Err(RuntimeError::InvalidKind),
            },
            0,
        )?;
        let value = self.build_record(kind, &[path, count, persistence])?;
        self.tagged(out, 0, value)
    }
    fn files_change_progress(
        result: &rava_host::files::Result<ChangeReceipt>,
    ) -> rava_host::files::Progress {
        use rava_host::files::Progress;
        match result {
            Ok(receipt) => Progress {
                completed: receipt.entries,
                uncertain: false,
            },
            Err(
                Failure::Domain(Issue::Interrupted(p))
                | Failure::ExecutionProgress { progress: p, .. },
            ) => *p,
            _ => Progress {
                completed: 0,
                uncertain: false,
            },
        }
    }
    fn files_publish_change(
        &mut self,
        out: u32,
        result: Result<Result<ChangeReceipt, Issue>, RuntimeError>,
        progress: rava_host::files::Progress,
    ) -> Result<u64, RuntimeError> {
        let published = match result {
            Ok(Ok(receipt)) => self.files_receipt(out, receipt),
            Ok(Err(issue)) => self.files_failure(out, issue),
            Err(fault) => Err(fault),
        };
        published.map_err(|fault| {
            if progress.completed == 0 && !progress.uncertain { return fault; }
            RuntimeError::Host(rava_host::HostError::resource(
                "publish filesystem change result", "filesystem change receipt",
                &format!("{} completed namespace changes; last change uncertain: {}; result publication failed: {fault}", progress.completed, progress.uncertain),
                "Inspect the completed changes before retrying.",
            ))
        })
    }
    pub(super) fn files_resource_slot(&mut self) -> Result<usize, RuntimeError> {
        self.codec_work(self.file_resource_charges.len())?;
        if let Some(index) = self.file_resource_charges.iter().position(|p| p.0 == 0) {
            return Ok(index);
        }
        if self.file_resource_charges.len() == self.file_resource_charges.capacity() {
            let old = self.file_resource_charges.capacity();
            let next = old
                .checked_mul(2)
                .map(|n| n.max(4))
                .ok_or(RuntimeError::InvalidKind)?;
            // Retained allowance covers this ledger, IO-handle map nodes and
            // cached internal grant state. Shared host arrays are charged from
            // their actual capacity by files_call.
            let charge =
                self.revised_charge(0, next.checked_mul(1024).ok_or(RuntimeError::InvalidKind)?)?;
            self.file_resource_charges
                .try_reserve_exact(next - self.file_resource_charges.len())
                .map_err(|_| RuntimeError::allocation("filesystem resource table", None))?;
            self.charged_bytes = charge - old * 1024;
        }
        self.file_resource_charges.push((0, 0));
        Ok(self.file_resource_charges.len() - 1)
    }
    pub(super) fn files_release_charge(&mut self, handle: u64) {
        if let Some(slot) = self
            .file_resource_charges
            .iter_mut()
            .find(|p| p.0 == handle)
        {
            self.charged_bytes -= slot.1;
            *slot = (0, 0);
        }
    }
    pub(super) fn files_publish_resource(
        &mut self,
        out: u32,
        token: rava_host::extensions::ResourceRef,
        bytes: usize,
        slot: usize,
    ) -> Result<u64, RuntimeError> {
        let mut handle = None;
        let mut charged = false;
        let result = (|| {
            self.collection_temporary = self
                .collection_temporary
                .checked_sub(bytes)
                .ok_or(RuntimeError::InvalidKind)?;
            self.charged_bytes = self.revised_charge(0, bytes)?;
            charged = true;
            let value = self.io_value(self.payload_kind(out, 0)?, token)?;
            let (id, _) = self.io_resource(value, self.payload_kind(out, 0)?)?;
            handle = Some(id);
            self.file_resource_charges[slot] = (id, bytes);
            self.tagged(out, 0, value)
        })();
        if result.is_err() {
            self.host.discard_file_resource(token, self.resource_task);
            if let Some(id) = handle {
                self.io_handles.remove(&id);
                self.files_release_charge(id);
            } else if charged {
                self.charged_bytes -= bytes;
            }
        }
        result
    }
    /// `restrict file read`, `restrict file write`, `limit file read` and `limit file write`.
    fn files_narrowing(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let kind = if code % 2 == 1 {
            Kind::FileRead
        } else {
            Kind::FileWrite
        };
        let grant = match self.grant_value(args[1].0, args[1].1, kind) {
            Ok(g) => g,
            Err(_) => return self.files_failure(out, Issue::Denied),
        };
        let narrowing = if code <= 384 {
            // The action cases in their declared order.
            let order: &[Actions] = if kind == Kind::FileRead {
                &[Actions::READ, Actions::INSPECT, Actions::LIST]
            } else {
                &[
                    Actions::CREATE,
                    Actions::REPLACE,
                    Actions::RENAME,
                    Actions::REMOVE,
                ]
            };
            let (list, list_kind) = args[0];
            let element = self.list_shape(list_kind)?.1;
            let mut actions = Actions::NONE;
            for value in self.list_values(list, list_kind)? {
                let case = self.variant(value, element)?.case;
                actions = actions.union(*order.get(case).ok_or(RuntimeError::InvalidKind)?);
            }
            Narrowing::Actions(actions)
        } else {
            // A total beyond 64 bits is no tighter than no total.
            Narrowing::Total(self.ri(args[0].0, args[0].1)?.to_u64().unwrap_or(u64::MAX))
        };
        match self.files_call(4096, |h, b| {
            let g = h.narrow_file_with(grant, narrowing, kind, b)?;
            Ok((g, b.bytes))
        })? {
            Err(issue) => self.files_failure(out, issue),
            Ok((grant, bytes)) => {
                self.collection_temporary -= bytes;
                let value = self.narrowed_value(self.payload_kind(out, 0)?, grant, bytes)?;
                self.tagged(out, 0, value)
            }
        }
    }
    pub(super) fn files_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let kinds: Vec<_> = args.iter().map(|p| p.1).collect();
        rava_core::files::validate_operation(self, code, &kinds, out)
            .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        let op = rava_core::files::OPERATIONS
            .iter()
            .find(|op| op.code == code)
            .ok_or(RuntimeError::InvalidKind)?;
        let allowed = self.effect_frames.last().copied().unwrap_or(0);
        if op.effects & !allowed != 0 {
            return Err(RuntimeError::Host(rava_host::HostError::effects(
                op.name,
                effect_names(op.effects),
                effect_names(allowed),
            )));
        }
        self.tick()?;
        if (394..=398).contains(&code) {
            let grant = if matches!(code, 394 | 397) {
                "FileRead"
            } else {
                "FileWrite"
            };
            return self.domain_stream(code - 245, grant, args, out);
        }
        if code == 328 {
            return self.wrapped_string(out, String::new());
        }
        if code == 340 {
            return self.files_snapshot_changes(args, out);
        }
        let (a, ak) = args[0];
        if code == 350 {
            let (_, token) = self.io_resource(a, ak)?;
            let task = self.resource_task;
            return match self.files_call(1024, |h, b| h.temporary_path(token, task, b))? {
                Ok(path) => self.wrapped_string(out, path),
                Err(_) => Err(RuntimeError::Host(rava_host::HostError::resource(
                    "temporary path",
                    "temporary directory",
                    "The owner or its grant is no longer usable.",
                    "Use the live owner before finishing or revoking its grant.",
                ))),
            };
        }
        if code == 351 {
            let (handle, token) = self.io_resource(a, ak)?;
            // Finish accepts the exact original grant even after revocation.
            let requested = self
                .ri(args[1].0, args[1].1)?
                .to_u128()
                .and_then(|n| self.host.grant_of(n));
            let task = self.resource_task;
            let mut progress = rava_host::files::Progress {
                completed: 0,
                uncertain: false,
            };
            let finished = self.host.finish_temporary_directory_with_progress(
                token,
                task,
                requested,
                &mut progress,
            );
            self.io_handles.remove(&handle);
            self.files_release_charge(handle);
            let result = self.files_call(4096, |_, _| finished);
            return self.files_publish_change(out, result, progress);
        }
        if (383..=386).contains(&code) {
            return self.files_narrowing(code, args, out);
        }
        let path = self.files_path(a, ak)?;
        match code {
            329 => {
                let name = self.files_text(args[1].0)?;
                let len = path
                    .len()
                    .checked_add(name.len() + usize::from(!path.is_empty()))
                    .ok_or(RuntimeError::InvalidKind)?;
                if name.is_empty() || name.contains('/') || len > 4096 {
                    return self.failed(out, "InvalidPath");
                }
                self.temporary(len, 1)?;
                let joined = if path.is_empty() {
                    name
                } else {
                    format!("{path}/{name}")
                };
                if rava_host::files::path(&joined).is_err() {
                    return self.failed(out, "InvalidPath");
                }
                let value = self.wrapped_string(self.payload_kind(out, 0)?, joined)?;
                self.tagged(out, 0, value)
            }
            330 | 331 => {
                if path.is_empty() {
                    return self.tagged(out, 1, 0);
                }
                let (parent, name) = path.rsplit_once('/').unwrap_or(("", &path));
                let value = if code == 330 {
                    self.wrapped_string(self.payload_kind(out, 0)?, parent.into())?
                } else {
                    self.allocate_string(name.into())?
                };
                self.tagged(out, 0, value)
            }
            332 => {
                let mut values = self.vector(if path.is_empty() {
                    0
                } else {
                    path.split('/').count()
                })?;
                for p in path.split('/').filter(|p| !p.is_empty()) {
                    values.push(self.allocate_string(p.into())?);
                }
                self.build_list(out, &values)
            }
            333 => self.allocate_string(if path.is_empty() { ".".into() } else { path }),
            334 | 335 | 381 | 382 => {
                let kind = if matches!(code, 334 | 381) {
                    Kind::FileRead
                } else {
                    Kind::FileWrite
                };
                let narrowing = if code < 381 {
                    Narrowing::Folder(&path)
                } else {
                    Narrowing::File(&path)
                };
                let grant = match self.grant_value(args[1].0, args[1].1, kind) {
                    Ok(g) => g,
                    Err(_) => return self.files_failure(out, Issue::Denied),
                };
                match self.files_call(4096, |h, b| {
                    let g = h.narrow_file_with(grant, narrowing, kind, b)?;
                    Ok((g, b.bytes))
                })? {
                    Err(issue) => self.files_failure(out, issue),
                    Ok((grant, bytes)) => {
                        // The host's bytes stay charged while the narrowed grant lives.
                        self.collection_temporary -= bytes;
                        let value =
                            self.narrowed_value(self.payload_kind(out, 0)?, grant, bytes)?;
                        self.tagged(out, 0, value)
                    }
                }
            }
            336..=339 => {
                let index = if code == 337 || code == 339 { 2 } else { 1 };
                let grant = match self.grant_value(args[index].0, args[index].1, Kind::FileRead) {
                    Ok(g) => g,
                    Err(_) => return self.files_failure(out, Issue::Denied),
                };
                if code == 338 {
                    return match self.files_call(4096, |h, b| h.file_info(grant, &path, b))? {
                        Ok(info) => {
                            let value = self.files_info(self.payload_kind(out, 0)?, &info)?;
                            self.tagged(out, 0, value)
                        }
                        Err(issue) => self.files_failure(out, issue),
                    };
                }
                let depth = if code == 336 {
                    1
                } else {
                    self.ri(args[1].0, args[1].1)?
                        .to_usize()
                        .unwrap_or(usize::MAX)
                };
                let max = self.budgets.collection_entries;
                match self.files_call(4096, |h, b| h.file_listing(grant, &path, depth, b))? {
                    Err(issue) => self.files_failure(out, issue),
                    Ok(items) => {
                        if items.len() > max {
                            return Err(RuntimeError::budget(
                                "collection entries",
                                max as u64,
                                Some(items.len() as u64),
                            ));
                        }
                        let result_kind = self.payload_kind(out, 0)?;
                        let list_kind = if code == 339 {
                            self.field_kind(result_kind, 0)?
                        } else {
                            result_kind
                        };
                        let list = self.files_items(list_kind, &items, code)?;
                        let value = if code == 339 {
                            self.build_record(result_kind, &[list])?
                        } else {
                            list
                        };
                        self.tagged(out, 0, value)
                    }
                }
            }
            341 | 348 | 349 => {
                let kind = if code == 341 {
                    Kind::FileRead
                } else {
                    Kind::FileWrite
                };
                let grant = match self.grant_value(args[1].0, args[1].1, kind) {
                    Ok(g) => g,
                    Err(_) => {
                        return match code {
                            341 => self.read_failure(out, rava_host::ReadIssue::Denied),
                            348 => self.write_failure(out, rava_host::WriteIssue::Denied),
                            _ => self.files_failure(out, Issue::Denied),
                        };
                    }
                };
                let task = self.resource_task;
                let slot = self.files_resource_slot()?;
                let table_before = self.file_table_charge;
                if code == 349 {
                    return match self.files_call(4096, |h, b| {
                        let token = h.make_temporary_directory(grant, &path, task, b)?;
                        Ok((token, b.bytes))
                    })? {
                        Ok((token, bytes)) => self.files_publish_resource(
                            out,
                            token,
                            bytes - (self.file_table_charge - table_before),
                            slot,
                        ),
                        Err(issue) => self.files_failure(out, issue),
                    };
                }
                if code == 341 {
                    match self.files_call(4096, |h, b| {
                        let v = h.open_file_reader(grant, &path, task, b)?;
                        Ok((v, b.bytes))
                    })? {
                        Ok((Ok(token), bytes)) => self.files_publish_resource(
                            out,
                            token,
                            bytes - (self.file_table_charge - table_before),
                            slot,
                        ),
                        Ok((Err(issue), _)) => self.read_failure(out, issue),
                        Err(_) => self.read_failure(out, rava_host::ReadIssue::Denied),
                    }
                } else {
                    match self.files_call(4096, |h, b| {
                        let v = h.open_file_writer(grant, &path, task, b)?;
                        Ok((v, b.bytes))
                    })? {
                        Ok((Ok(token), bytes)) => self.files_publish_resource(
                            out,
                            token,
                            bytes - (self.file_table_charge - table_before),
                            slot,
                        ),
                        Ok((Err(issue), _)) => self.write_failure(out, issue),
                        Err(_) => self.write_failure(out, rava_host::WriteIssue::Denied),
                    }
                }
            }
            342..=347 => {
                let gi = if code == 347 { 2 } else { 1 };
                let grant = match self.grant_value(args[gi].0, args[gi].1, Kind::FileWrite) {
                    Ok(g) => g,
                    Err(_) => return self.files_failure(out, Issue::Denied),
                };
                let destination = if code == 347 {
                    Some(self.files_path(args[1].0, args[1].1)?)
                } else {
                    None
                };
                let action = match code {
                    342 => Change::Create,
                    343 => Change::CreateParents,
                    344 => Change::RemoveFile,
                    345 => Change::RemoveEmpty,
                    346 => Change::RemoveTree,
                    _ => Change::Move,
                };
                let mut progress = rava_host::files::Progress {
                    completed: 0,
                    uncertain: false,
                };
                let result = self.files_call(4096, |h, b| {
                    let result = h.file_change(grant, &path, destination.as_deref(), action, b);
                    progress = Self::files_change_progress(&result);
                    result
                });
                self.files_publish_change(out, result, progress)
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }
}
