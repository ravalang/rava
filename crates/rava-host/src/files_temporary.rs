//! One captured directory owner and its bounded consuming settlement.
use super::*;
use crate::{
    extensions::{CloseFailure, Commitment, ResourceDriver, ResourceRef, Settlement},
    files::{self, Budget, Change, ChangeReceipt, Failure, Issue, Result, TemporaryDriver},
    transport::Cancellation,
};
use std::os::unix::fs::MetadataExt;

pub(crate) const CLEANUP_BYTES: usize = 1 << 20;
const CLEANUP_STEPS: usize = 1_000_000;
static SERIAL: AtomicUsize = AtomicUsize::new(0);
enum Identity {
    Real(std::fs::File),
    Memory(files_memory::Root),
}
struct Temporary {
    parent: Storage,
    child: Identity,
    name: String,
    path: String,
    grant: Grant,
    nodes: files_memory::Nodes,
    leases: files_lease::Shared,
    lease: Option<Arc<files_lease::Lease>>,
    maximum_entries: usize,
    persistence: Persistence,
    cleanup: Option<process_guard::Ticket>,
    settled: bool,
}
impl Temporary {
    fn settle(&mut self) -> Result<ChangeReceipt> {
        if self.settled {
            return Err(Issue::Denied.into());
        }
        // Mark before attempting cleanup: release never retries a reported failure.
        self.settled = true;
        if let Some(ticket) = &self.cleanup {
            ticket.cancel();
        }
        let cancellation = Cancellation::default();
        let mut b = Budget {
            maximum_entries: self.maximum_entries,
            maximum_bytes: CLEANUP_BYTES,
            maximum_steps: CLEANUP_STEPS,
            entries: 0,
            bytes: 0,
            retained_metadata: 0,
            steps: 0,
            cancellation: &cancellation,
            active: Vec::new(),
        };
        let result = (|| {
            let leases = self
                .leases
                .lock()
                .map_err(|_| Issue::Other("namespace-lock"))?;
            leases.check(&self.parent, &self.name, self.lease.as_ref(), &mut b)?;
            match (&self.parent, &self.child) {
                (Storage::Real(parent), Identity::Real(child)) => {
                    let expected = child.metadata().map_err(Issue::from)?;
                    let observed = files_unix::entry_identity(parent, &self.name)?;
                    if observed != (expected.dev(), expected.ino()) {
                        return Err(Issue::Denied.into());
                    }
                    files_unix::change(
                        parent,
                        &self.name,
                        None,
                        Change::RemoveTree,
                        self.persistence,
                        &mut b,
                    )
                }
                (Storage::Memory(files, parent), Identity::Memory(child)) => {
                    let actual = files_memory::budgeted_root(child, &mut b)?;
                    let root = files_memory::budgeted_root(parent, &mut b)?;
                    let expected = files_memory::join_path(
                        &root,
                        std::iter::once(self.name.as_bytes()),
                        &mut b,
                    )?;
                    b.visit(
                        actual
                            .as_os_str()
                            .len()
                            .saturating_add(expected.as_os_str().len()),
                    )?;
                    if actual != expected {
                        return Err(Issue::Denied.into());
                    }
                    files_memory::change(
                        files,
                        &self.nodes,
                        parent,
                        &self.name,
                        None,
                        Change::RemoveTree,
                        self.persistence,
                        &mut b,
                    )
                }
                _ => Err(Issue::Denied.into()),
            }
        })();
        self.lease.take();
        if let Some(ticket) = self.cleanup.take() {
            ticket.settle();
        }
        result.map(|mut receipt| {
            receipt.path = std::mem::take(&mut self.path);
            receipt
        })
    }
}
impl TemporaryDriver for Temporary {
    fn path(&self, b: &mut Budget<'_>) -> Result<String> {
        String::from_utf8(b.copy(self.path.as_bytes())?).map_err(|_| Issue::Denied.into())
    }
    fn finish(
        &mut self,
        requested: Option<Grant>,
        progress: &mut files::Progress,
    ) -> Result<ChangeReceipt> {
        let same = requested == Some(self.grant);
        let result = self.settle();
        *progress = match &result {
            Ok(receipt) => files::Progress {
                completed: receipt.entries,
                uncertain: false,
            },
            Err(
                Failure::Domain(Issue::Interrupted(p))
                | Failure::ExecutionProgress { progress: p, .. },
            ) => *p,
            _ => files::Progress {
                completed: 0,
                uncertain: false,
            },
        };
        match result {
            Err(error) if !matches!(error, Failure::Domain(_)) => Err(error),
            result if same => result,
            _ => Err(Issue::Denied.into()),
        }
    }
}
impl ResourceDriver for Temporary {
    fn close(&mut self) -> std::result::Result<Settlement, CloseFailure> {
        self.settle()
            .map(|r| Settlement {
                commitment: Commitment::Committed,
                detail: format!("{} entries removed", r.entries),
            })
            .map_err(|_| CloseFailure {
                commitment: Commitment::Unknown,
                reason: "temporary-cleanup",
            })
    }
    fn cancel(&mut self) {}
    fn release(&mut self) {
        if !self.settled {
            let _ = self.settle();
        }
    }
    fn temporary(&mut self) -> Option<&mut dyn TemporaryDriver> {
        Some(self)
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        self.release();
    }
}

impl Host {
    pub fn make_temporary_directory(
        &mut self,
        grant: Grant,
        inside: &str,
        task: extensions::TaskId,
        b: &mut Budget<'_>,
    ) -> Result<ResourceRef> {
        files::path(inside)?;
        let policy = self.file_policy(grant, Kind::FileWrite)?;
        // A temporary folder is created now and removed when it finishes.
        if !policy.actions.contains(files::Actions::REMOVE) {
            return Err(Issue::Denied.into());
        }
        let inside = &self.scoped_path(grant, Kind::FileWrite, files::Actions::CREATE, inside)?;
        b.hold(
            CLEANUP_BYTES
                .checked_add(16_384)
                .and_then(|n| n.checked_add(inside.len().checked_mul(8)?))
                .ok_or(Failure::Allocation)?,
        )?;
        b.maximum_entries = b.maximum_entries.min(policy.maximum_entries);
        b.active = self.file_active(grant, Kind::FileWrite)?;
        b.visit(inside.len() + 1)?;
        let table_grant = self.file_table_grant(grant, Kind::FileWrite)?;
        let reservation = self
            .table()
            .map_err(|_| Failure::GuardUnavailable)?
            .reserve_resource(table_grant, "Rava.Files.TemporaryDirectory", task, b)?;
        let guard = self
            .io_work()
            .map(|p| (p.process_guard.clone(), p.cleanup_grace))
            .unwrap_or((
                process_guard::ProcessGuard::local().map_err(|_| Failure::GuardUnavailable)?,
                RELEASE_CLEANUP_GRACE,
            ));
        let mut cleanup = Some(
            guard
                .0
                .reserve(guard.1)
                .map_err(|_| Failure::GuardUnavailable)?,
        );
        let ticket = self.file_guard(b.cancellation)?;
        let result = (|| {
            let entry = self
                .entry(grant, Kind::FileWrite)
                .map_err(|_| Issue::Denied)?;
            let mut leases = self
                .file_leases
                .lock()
                .map_err(|_| Issue::Other("namespace-lock"))?;
            let parent = match &entry.storage {
                Storage::Real(root) => Storage::Real(files_unix::directory(root, inside)?),
                Storage::Memory(files, root) => {
                    if files_memory::metadata(files, &self.file_nodes, root, inside, b)?.kind
                        != files::EntryKind::Directory
                    {
                        return Err(Issue::NotADirectory.into());
                    }
                    let root = files_memory::budgeted_root(root, b)?;
                    let path =
                        files_memory::join_path(&root, std::iter::once(inside.as_bytes()), b)?;
                    let captured = self
                        .file_nodes
                        .lock()
                        .map_err(|_| Issue::Other("memory-lock"))?
                        .bounded_root(path, b)?;
                    Storage::Memory(files.clone(), captured)
                }
                Storage::None => return Err(Issue::Denied.into()),
            };
            leases.reserve(b)?;
            for _ in 0..128 {
                b.visit(1)?;
                b.hold(128)?;
                let name = format!(
                    ".rava-tmp-{}-{}",
                    std::process::id(),
                    SERIAL.fetch_add(1, Ordering::Relaxed)
                );
                b.hold(
                    inside
                        .len()
                        .checked_add(name.len() + 1)
                        .ok_or(Failure::Allocation)?,
                )?;
                let path = if inside.is_empty() {
                    name.clone()
                } else {
                    format!("{inside}/{name}")
                };
                files::path(&path)?;
                let created = match &parent {
                    Storage::Real(root) => {
                        let mut protected = files_lease::real_protection(root, root, b)?;
                        b.entry()?;
                        let (child, (dev, ino)) =
                            match files_unix::create_owned(root, name.as_bytes(), &mut cleanup) {
                                Ok(child) => child,
                                Err(Failure::Domain(Issue::AlreadyExists)) => continue,
                                Err(error) => return Err(error),
                            };
                        protected[0] = files_lease::Identity::Real(dev, ino);
                        (Identity::Real(child), protected)
                    }
                    Storage::Memory(files, root) => {
                        let root = files_memory::budgeted_root(root, b)?;
                        let absolute =
                            files_memory::join_path(&root, std::iter::once(name.as_bytes()), b)?;
                        let mut nodes = self
                            .file_nodes
                            .lock()
                            .map_err(|_| Issue::Other("memory-lock"))?;
                        if nodes.contains_key(&absolute)
                            || files
                                .lock()
                                .map_err(|_| Issue::Other("memory-lock"))?
                                .contains_key(&absolute)
                        {
                            continue;
                        }
                        let protected = files_lease::memory_protection(&absolute, b)?;
                        let copy =
                            files_memory::join_path(&root, std::iter::once(name.as_bytes()), b)?;
                        let child = nodes.bounded_root(copy, b)?;
                        b.hold(192)?;
                        b.entry()?;
                        nodes.insert(
                            absolute,
                            files_memory::Node {
                                kind: files::EntryKind::Directory,
                            },
                        );
                        (Identity::Memory(child), protected)
                    }
                    Storage::None => unreachable!(),
                };
                let lease = leases.admit_reserved(created.1);
                let temporary = Temporary {
                    parent,
                    child: created.0,
                    name,
                    path,
                    grant,
                    nodes: self.file_nodes.clone(),
                    leases: self.file_leases.clone(),
                    lease: Some(lease),
                    maximum_entries: policy.maximum_entries,
                    persistence: entry.request.persistence,
                    cleanup: cleanup.take(),
                    settled: false,
                };
                drop(leases);
                return Ok(temporary);
            }
            Err(Issue::AlreadyExists.into())
        })();
        ticket.settle();
        let temporary = result?;
        // The complete owner exists before any fallible post-create work.
        b.visit(0)?;
        if temporary.persistence == Persistence::Durable {
            let ticket = self.file_guard(b.cancellation)?;
            let result = match (&temporary.parent, &temporary.child) {
                (Storage::Real(parent), Identity::Real(child)) => child
                    .sync_all()
                    .and_then(|()| parent.sync_all())
                    .map_err(|_| Issue::UnsupportedGuarantee),
                _ => Ok(()),
            };
            ticket.settle();
            result?;
        }
        #[cfg(test)]
        tests::after_sync();
        b.visit(0)?;
        let mut driver = Some(Box::new(temporary) as Box<dyn ResourceDriver>);
        let result = {
            let mut table = self.table().map_err(|_| Issue::Other("resource-table"))?;
            #[cfg(test)]
            tests::after_table_lock();
            b.visit(0)?;
            table.publish_reserved(reservation, task, b.bytes as u64, &mut driver)
        };
        if let Some(mut driver) = driver {
            driver.release();
        }
        result.map_err(|_| Failure::Domain(Issue::Denied))
    }
    pub fn temporary_path(
        &self,
        token: ResourceRef,
        task: extensions::TaskId,
        b: &mut Budget<'_>,
    ) -> Result<String> {
        self.table()
            .map_err(|_| Issue::Other("resource-table"))?
            .borrow(token, task, |driver| {
                driver
                    .temporary()
                    .ok_or(Failure::Domain(Issue::Denied))?
                    .path(b)
            })
            .map_err(|_| Failure::Domain(Issue::Denied))?
    }
    pub fn finish_temporary_directory(
        &self,
        token: ResourceRef,
        task: extensions::TaskId,
        grant: Option<Grant>,
    ) -> Result<ChangeReceipt> {
        self.finish_temporary_directory_with_progress(
            token,
            task,
            grant,
            &mut files::Progress {
                completed: 0,
                uncertain: false,
            },
        )
    }
    /// Cleanup progress survives a typed authority refusal for result publication.
    pub fn finish_temporary_directory_with_progress(
        &self,
        token: ResourceRef,
        task: extensions::TaskId,
        grant: Option<Grant>,
        progress: &mut files::Progress,
    ) -> Result<ChangeReceipt> {
        *progress = files::Progress {
            completed: 0,
            uncertain: false,
        };
        if token.kind() != "Rava.Files.TemporaryDirectory" {
            return Err(Issue::Denied.into());
        }
        let mut used = self
            .table()
            .map_err(|_| Issue::Other("resource-table"))?
            .begin_settlement(token, task)
            .map_err(|_| Issue::Denied)?;
        let result = used
            .driver
            .temporary()
            .ok_or(Failure::Domain(Issue::Denied))
            .and_then(|driver| driver.finish(grant, progress));
        self.table()
            .map_err(|_| Issue::Other("resource-table"))?
            .end_settlement(used);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    thread_local! {
        static AFTER_SYNC: RefCell<Option<Cancellation>> = const { RefCell::new(None) };
        static AFTER_TABLE: RefCell<Option<Cancellation>> = const { RefCell::new(None) };
    }
    pub(super) fn after_sync() {
        AFTER_SYNC.with(|c| {
            if let Some(c) = c.borrow_mut().take() {
                c.cancel();
            }
        });
    }
    pub(super) fn after_table_lock() {
        AFTER_TABLE.with(|c| {
            if let Some(c) = c.borrow_mut().take() {
                c.cancel();
            }
        });
    }
    #[test]
    fn cancellation_after_sync_or_table_wait_rolls_back_the_complete_owner() {
        for after_sync in [false, true] {
            let mut h = Host::memory();
            let w = h
                .grant(Request {
                    name: "files".into(),
                    kind: Kind::FileWrite,
                    root: None,
                    maximum: 16,
                    persistence: Persistence::Durable,
                    provider: None,
                    file_policy: Some(files::Policy::legacy(16, true)),
                })
                .unwrap();
            let c = Cancellation::default();
            if after_sync {
                AFTER_SYNC.with(|s| *s.borrow_mut() = Some(c.clone()));
            } else {
                AFTER_TABLE.with(|s| *s.borrow_mut() = Some(c.clone()));
            }
            let mut b = Budget {
                maximum_entries: 16,
                maximum_bytes: 16 << 20,
                maximum_steps: 1_000_000,
                entries: 0,
                bytes: 0,
                retained_metadata: 0,
                steps: 0,
                cancellation: &c,
                active: Vec::new(),
            };
            assert!(matches!(
                h.make_temporary_directory(w, "", 1, &mut b),
                Err(Failure::Domain(Issue::Interrupted(_)))
            ));
            assert_eq!(h.table().unwrap().live(), 0);
            assert!(h.file_nodes.lock().unwrap().is_empty());
        }
    }
}
