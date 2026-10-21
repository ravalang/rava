//! Database grants: a launch grant's policy and the one pool its narrowings share, selection of
//! one database by name, and the leases and cursors programs acquire. Every operation consumes
//! its lease or cursor and publishes a fresh one when it succeeds; a failure settles the session
//! before it returns.
pub mod migrations;
mod sqlite;
mod sqlite_memory;
mod sqlite_vfs;
#[cfg(test)]
mod tests;
pub mod types;

pub use types::*;

/// The SQLite compile options of Rava.Database, as `LIBSQLITE3_FLAGS`. The workspace's
/// `.cargo/config.toml` carries the same text, and every build configuration the host writes
/// for a native build sets it.
pub const SQLITE_FLAGS: &str = "-USQLITE_USE_URI -USQLITE_ENABLE_LOAD_EXTENSION -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_TEMP_STORE=3 -DSQLITE_MAX_WORKER_THREADS=0 -DSQLITE_MAX_MMAP_SIZE=0 -DSQLITE_TRUSTED_SCHEMA=0 -DSQLITE_DEFAULT_SYNCHRONOUS=3 -DSQLITE_DQS=0 -USQLITE_ENABLE_FTS3 -USQLITE_ENABLE_FTS3_PARENTHESIS -USQLITE_ENABLE_FTS5 -USQLITE_ENABLE_RTREE -USQLITE_ENABLE_DBSTAT_VTAB -USQLITE_ENABLE_STAT4 -USQLITE_SOUNDEX -USQLITE_ENABLE_COLUMN_METADATA";

use crate::{
    EffectiveWait, Grant, Host, HostError, Kind, Persistence, Request,
    database_policy::{DatabaseActions, DatabasePolicy, Databases as Names, valid_name},
    extensions::{
        CloseFailure, Commitment as TableCommitment, GrantRef, ResourceDriver, ResourceRef,
        ResourceReservation, Settlement, TaskId,
    },
    files,
    ledger::Ledgers,
    transport::Cancellation,
};
pub(crate) use sqlite::QueryLimits;
use sqlite::{Opening, Session};
use sqlite_vfs::{Root, StorageTotal};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// The connections of one launch grant, shared by every grant narrowed from it.
pub(crate) struct Pool {
    root: Arc<Root>,
    live_limit: usize,
    waiter_limit: usize,
    reuse: bool,
    state: Mutex<PoolState>,
    freed: Condvar,
    /// The work total, shared by every session of the launch grant.
    work: Arc<AtomicU64>,
    /// The operations total: one for each statement admitted.
    operations: Ledgers,
    /// The launch grant's active flag: once it is revoked, no session returns to the pool.
    owner: Arc<AtomicBool>,
}

impl Pool {
    fn revoked(&self) -> bool {
        !self.owner.load(Ordering::Acquire)
    }

    /// Close every idle session and wake the waiters.
    fn close_idle(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let idle = std::mem::take(&mut state.idle);
        state.live -= idle.len();
        drop(state);
        self.freed.notify_all();
        drop(idle);
    }
}

/// Whether revocation or a lifetime's end reached any grant of a lineage.
fn revoked(active: &[Arc<AtomicBool>]) -> bool {
    active.iter().any(|flag| !flag.load(Ordering::Acquire))
}

#[derive(Default)]
struct PoolState {
    live: usize,
    waiting: usize,
    idle: Vec<Session>,
    /// Waiters in arrival order; only the first may take a slot that frees.
    queue: std::collections::VecDeque<u64>,
    next_ticket: u64,
}

impl std::fmt::Debug for Pool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pool")
            .field("live_limit", &self.live_limit)
            .finish_non_exhaustive()
    }
}

/// One installed database grant.
#[derive(Debug)]
pub(crate) struct DatabaseGrantState {
    pub policy: DatabasePolicy,
    pool: Arc<Pool>,
    totals: Vec<StorageTotal>,
    /// The database a selection names, and whether acquisition may create it.
    selected: Option<(String, bool)>,
}

/// All database grants of a host and its task hosts.
#[derive(Clone, Debug, Default)]
pub(crate) struct Databases {
    pub grants: BTreeMap<usize, Arc<DatabaseGrantState>>,
}

/// A live session and its pool slot, held by a lease or a cursor resource.
pub struct Held {
    session: Option<Session>,
    pool: Arc<Pool>,
    /// The grant the session was acquired under, as the resource table knows it; none for a
    /// migration's own session.
    table_grant: Option<GrantRef>,
    /// Bounds of the query a cursor runs.
    limits: QueryLimits,
    /// The process guard and cleanup grace that bound discarding the session.
    guard: Option<(crate::process_guard::ProcessGuard, Duration)>,
    /// The active flags of the grant's lineage: revocation stops a running step.
    active: Vec<Arc<AtomicBool>>,
}

impl Held {
    /// Discard the session: roll back, close, and free its pool slot. Returns what is known of
    /// the transaction and each cleanup failure.
    fn discard(&mut self) -> (Commitment, Vec<CleanupFailure>) {
        let Some(session) = self.session.take() else {
            return (Commitment::Unknown, Vec::new());
        };
        let settled = session.discard(self.guard.clone());
        let mut state = self.pool.state.lock().unwrap_or_else(|e| e.into_inner());
        state.live -= 1;
        drop(state);
        self.pool.freed.notify_all();
        settled
    }

    /// Give the session back to its pool when it may be reused, otherwise discard it.
    fn settle(mut self, reuse: bool) -> (bool, Commitment, Vec<CleanupFailure>) {
        let Some(mut session) = self.session.take() else {
            return (false, Commitment::Unknown, Vec::new());
        };
        if self.pool.revoked() {
            self.pool.close_idle();
        } else if reuse && self.pool.reuse && session.reset() {
            let transaction = session.transaction;
            self.pool
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .idle
                .push(session);
            self.pool.freed.notify_all();
            return (true, transaction, Vec::new());
        }
        self.session = Some(session);
        let (transaction, cleanup) = self.discard();
        (false, transaction, cleanup)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.session.is_some() {
            let _ = self.discard();
        }
    }
}

/// A close receipt, or the failure its cleanup gave, keeping what is known of the transaction.
fn closed(
    operation: DatabaseOperation,
    reused: bool,
    transaction: Commitment,
    cleanup: Vec<CleanupFailure>,
) -> Result<CloseReceipt, DatabaseFailure> {
    match cleanup.first() {
        None => Ok(CloseReceipt {
            reused,
            transaction,
        }),
        Some(first) => Err(DatabaseFailure {
            commitment: transaction,
            cleanup: cleanup.clone(),
            ..DatabaseFailure::new(operation, first.reason)
        }),
    }
}

/// The resource driver of a lease or a cursor.
struct LeaseDriver {
    held: Option<Held>,
}

impl ResourceDriver for LeaseDriver {
    fn close(&mut self) -> Result<Settlement, CloseFailure> {
        self.held = None;
        Ok(Settlement {
            commitment: TableCommitment::Committed,
            detail: "closed".into(),
        })
    }
    fn cancel(&mut self) {}
    /// Scope exit, faults and cancellation close the session, which rolls back an open
    /// transaction; nothing is committed.
    fn release(&mut self) {
        self.held = None;
    }
    fn database(&mut self) -> Option<&mut Option<Held>> {
        Some(&mut self.held)
    }
}

/// What a narrowing keeps of a database grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DatabaseNarrowing {
    /// One database by name; `create` lets acquisition create it.
    Select { name: String, create: bool },
    /// Exactly these actions, each already held.
    Restrict(DatabaseActions),
    /// A storage total no larger than any the grant already has.
    Storage(u64),
}

/// The options of `begin transaction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransactionOptions {
    pub isolation: Isolation,
    pub read_only: bool,
}

/// An unbounded wait still ends; the host's quotas, revocation and cancellation bound it.
const UNBOUNDED: Duration = Duration::from_secs(365 * 24 * 60 * 60);

fn deadline(wait: EffectiveWait) -> Option<Instant> {
    match wait {
        EffectiveWait::Immediate => None,
        EffectiveWait::Until(at) => Some(at),
        EffectiveWait::Unbounded => Some(
            Instant::now()
                .checked_add(UNBOUNDED)
                .unwrap_or_else(Instant::now),
        ),
    }
}

impl Host {
    /// Install a database grant: its folder is pinned and its pool created. Nothing is opened
    /// until a lease is acquired.
    pub fn database_grant(
        &mut self,
        name: &str,
        policy: DatabasePolicy,
    ) -> Result<Grant, HostError> {
        use crate::database_policy::{PROFILE_LIVE_LEASES, PROFILE_WAITERS};
        let root = Root::pin(&policy.root).map_err(|_| {
            HostError::request(
                name,
                "root",
                "Name a folder the launch can open without following a link.",
            )
        })?;
        let limits = policy.limits;
        let grant = self.grant_entry(Request {
            file_policy: None,
            provider: None,
            name: name.to_owned(),
            kind: Kind::Database,
            root: Some(policy.root.clone()),
            // The grant's bounds live in its policy; the entry's maximum is unused.
            maximum: 1,
            persistence: Persistence::Written,
        })?;
        let pool = Arc::new(Pool {
            root,
            live_limit: limits.live_leases.unwrap_or(PROFILE_LIVE_LEASES) as usize,
            waiter_limit: limits.waiters.unwrap_or(PROFILE_WAITERS) as usize,
            reuse: limits.pool_reuse.unwrap_or(true),
            state: Mutex::default(),
            freed: Condvar::new(),
            work: Arc::new(AtomicU64::new(limits.work_total.unwrap_or(u64::MAX))),
            operations: limits
                .operations_total
                .and_then(|total| Ledgers::default().with_total(total, None))
                .unwrap_or_default(),
            owner: self.entries[grant.index].active.clone(),
        });
        let totals = limits
            .storage_total
            .map(|total| {
                vec![StorageTotal {
                    total,
                    database: None,
                }]
            })
            .unwrap_or_default();
        self.databases.grants.insert(
            grant.index,
            Arc::new(DatabaseGrantState {
                policy,
                pool,
                totals,
                selected: None,
            }),
        );
        Ok(grant)
    }

    /// Revocation reached grant `index`: its pool's waiters wake to see it, and once the launch
    /// grant itself is revoked the pool's idle sessions close. Running steps see it through the
    /// active flags they hold.
    pub(crate) fn database_revoked(&self, index: usize) {
        if let Some(state) = self.databases.grants.get(&index) {
            if state.pool.revoked() {
                state.pool.close_idle();
            }
            state.pool.freed.notify_all();
        }
    }

    /// The policy of a live database grant.
    pub fn database_policy(&self, grant: Grant) -> Option<&DatabasePolicy> {
        self.entry(grant, Kind::Database).ok()?;
        self.databases
            .grants
            .get(&grant.index)
            .map(|state| &state.policy)
    }

    fn database_state(
        &self,
        grant: Grant,
        operation: DatabaseOperation,
    ) -> Result<Arc<DatabaseGrantState>, DatabaseFailure> {
        self.entry(grant, Kind::Database)
            .map_err(|_| DatabaseFailure::new(operation, DatabaseIssue::Denied))?;
        self.databases
            .grants
            .get(&grant.index)
            .cloned()
            .ok_or_else(|| DatabaseFailure::new(operation, DatabaseIssue::Denied))
    }

    /// A new database grant holding less than `grant`. It shares the grant's revocation,
    /// lifetime, totals and pool; asking for more than the grant holds is `Denied`.
    pub fn narrow_database(
        &mut self,
        grant: Grant,
        narrowing: DatabaseNarrowing,
    ) -> Result<Grant, DatabaseFailure> {
        let denied = || DatabaseFailure::new(DatabaseOperation::Acquire, DatabaseIssue::Denied);
        let parent = self.database_state(grant, DatabaseOperation::Acquire)?;
        let mut policy = parent.policy.clone();
        let mut selected = parent.selected.clone();
        let mut totals = parent.totals.clone();
        match &narrowing {
            DatabaseNarrowing::Select { name, create } => {
                if !valid_name(name)
                    || !parent.policy.allows(name)
                    || (*create && !parent.policy.actions.create)
                {
                    return Err(denied());
                }
                policy.databases = Names::Listed(vec![name.clone()]);
                selected = Some((name.clone(), *create));
            }
            DatabaseNarrowing::Restrict(actions) => {
                let held = parent.policy.actions;
                if (actions.read && !held.read)
                    || (actions.write && !held.write)
                    || (actions.create && !held.create)
                    || (actions.migrate && !held.migrate)
                {
                    return Err(denied());
                }
                policy.actions = *actions;
                if let Some((_, create)) = &mut selected {
                    *create &= actions.create;
                }
            }
            DatabaseNarrowing::Storage(total) => {
                if totals.iter().any(|held| *total > held.total) {
                    return Err(denied());
                }
                totals.push(StorageTotal {
                    total: *total,
                    database: selected
                        .as_ref()
                        .map(|(name, _)| name.clone())
                        .or_else(|| policy.single().map(str::to_owned)),
                });
            }
        }
        let narrowed = self
            .narrowed(grant, Kind::Database, |_| {})
            .map_err(|_| denied())?;
        self.databases.grants.insert(
            narrowed.index,
            Arc::new(DatabaseGrantState {
                policy,
                pool: parent.pool.clone(),
                totals,
                selected,
            }),
        );
        Ok(narrowed)
    }

    fn database_table_grant(&self, grant: Grant) -> Result<GrantRef, DatabaseFailure> {
        let denied = || DatabaseFailure::new(DatabaseOperation::Acquire, DatabaseIssue::Denied);
        let entry = self.entry(grant, Kind::Database).map_err(|_| denied())?;
        let mut cached = entry.file_resource_grant.lock().map_err(|_| denied())?;
        if let Some(value) = *cached {
            return Ok(value);
        }
        let flags = self
            .file_active(grant, Kind::Database)
            .map_err(|_| denied())?;
        let mut table = self.table().map_err(|_| denied())?;
        let value = table
            .issue_grant(Kind::Database.source())
            .map_err(|_| denied())?;
        table.bind_active(value, flags).map_err(|_| denied())?;
        *cached = Some(value);
        Ok(value)
    }

    fn database_reserve(
        &self,
        table_grant: GrantRef,
        kind: &str,
        task: TaskId,
        b: &mut files::Budget<'_>,
        operation: DatabaseOperation,
    ) -> Result<ResourceReservation, DatabaseFailure> {
        self.table()
            .map_err(|_| DatabaseFailure::new(operation, DatabaseIssue::Unavailable))?
            .reserve_resource(table_grant, kind, task, b)
            .map_err(|failure| {
                DatabaseFailure::new(
                    operation,
                    match failure {
                        files::Failure::Domain(files::Issue::Denied) => DatabaseIssue::Denied,
                        files::Failure::Domain(files::Issue::Interrupted(_)) => {
                            DatabaseIssue::Cancelled
                        }
                        _ => DatabaseIssue::LimitExceeded(DatabaseLimit::Pool),
                    },
                )
            })
    }

    fn database_publish(
        &self,
        reservation: ResourceReservation,
        task: TaskId,
        held: Held,
        operation: DatabaseOperation,
    ) -> Result<ResourceRef, DatabaseFailure> {
        let mut driver: Option<Box<dyn ResourceDriver>> =
            Some(Box::new(LeaseDriver { held: Some(held) }));
        let result = self
            .table()
            .map_err(|_| DatabaseFailure::new(operation, DatabaseIssue::Unavailable))?
            .publish_reserved(reservation, task, 0, &mut driver);
        if let Some(mut driver) = driver {
            driver.release();
        }
        result.map_err(|_| DatabaseFailure {
            commitment: Commitment::Unknown,
            ..DatabaseFailure::new(operation, DatabaseIssue::Denied)
        })
    }

    /// Take a lease's or a cursor's session out of the table; the resource is consumed.
    fn database_take(
        &self,
        token: ResourceRef,
        task: TaskId,
        kind: &str,
        operation: DatabaseOperation,
    ) -> Result<Held, DatabaseFailure> {
        let invalid = || DatabaseFailure::new(operation, DatabaseIssue::InvalidState);
        if token.kind() != kind {
            return Err(invalid());
        }
        let mut table = self
            .table()
            .map_err(|_| DatabaseFailure::new(operation, DatabaseIssue::Unavailable))?;
        let mut used = table.begin_settlement(token, task).map_err(|_| invalid())?;
        let held = used.driver.database().and_then(Option::take);
        table.end_settlement(used);
        held.ok_or_else(invalid)
    }

    /// A session for `name` from the grant's pool: an idle one of this database and mode, or a
    /// new one within the pool's limits, waiting within `wait` while the pool is full.
    #[allow(clippy::too_many_arguments)]
    fn database_session(
        &self,
        state: &DatabaseGrantState,
        name: String,
        create: bool,
        wait: EffectiveWait,
        cancellation: &Cancellation,
        active: &[Arc<AtomicBool>],
        operation: DatabaseOperation,
    ) -> Result<Session, DatabaseFailure> {
        let actions = state.policy.actions;
        let write = actions.write || actions.migrate;
        let pool = state.pool.clone();
        let until = deadline(wait);
        let session = {
            let mut pooled = pool.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut waiting = false;
            let mut ticket: Option<u64> = None;
            let outcome = loop {
                let turn = match ticket {
                    Some(mine) => pooled.queue.front() == Some(&mine),
                    None => pooled.queue.is_empty(),
                };
                if !turn {
                    // Someone arrived first; wait behind them.
                } else if let Some(index) = pooled
                    .idle
                    .iter()
                    .position(|session| session.database == name && session.write == write)
                {
                    break Ok(Some(pooled.idle.swap_remove(index)));
                } else if until.is_some() && pooled.live < pool.live_limit {
                    pooled.live += 1;
                    break Ok(None);
                } else if until.is_some() && !pooled.idle.is_empty() {
                    // A full pool closes an idle session of another database to make room.
                    let evicted = pooled.idle.remove(0);
                    drop(evicted);
                    break Ok(None);
                }
                let Some(at) = until else {
                    break Err(DatabaseIssue::WouldBlock);
                };
                if !waiting {
                    if pooled.waiting >= pool.waiter_limit {
                        break Err(DatabaseIssue::LimitExceeded(DatabaseLimit::Pool));
                    }
                    pooled.waiting += 1;
                    waiting = true;
                    let mine = pooled.next_ticket;
                    pooled.next_ticket += 1;
                    pooled.queue.push_back(mine);
                    ticket = Some(mine);
                }
                if revoked(active) {
                    break Err(DatabaseIssue::Denied);
                }
                if cancellation.is_cancelled() {
                    break Err(DatabaseIssue::Cancelled);
                }
                let Some(remaining) = at.checked_duration_since(Instant::now()) else {
                    break Err(DatabaseIssue::DeadlineExceeded);
                };
                pooled = pool
                    .freed
                    .wait_timeout(pooled, remaining.min(Duration::from_millis(20)))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            };
            if waiting {
                pooled.waiting -= 1;
            }
            if let Some(mine) = ticket {
                pooled.queue.retain(|queued| *queued != mine);
            }
            drop(pooled);
            pool.freed.notify_all();
            outcome.map_err(|issue| DatabaseFailure::new(operation, issue))?
        };
        let session = match session {
            Some(session) => session,
            None => {
                let opening = Opening {
                    native_bytes: state
                        .policy
                        .limits
                        .native_bytes
                        .unwrap_or(crate::database_policy::PROFILE_NATIVE_BYTES),
                    root: pool.root.clone(),
                    database: name,
                    rights: actions,
                    create,
                    totals: state.totals.clone(),
                    work: pool.work.clone(),
                };
                match Session::open(opening, until.unwrap_or_else(Instant::now)) {
                    Ok(session) => session,
                    Err(failure) => {
                        pool.state.lock().unwrap_or_else(|e| e.into_inner()).live -= 1;
                        pool.freed.notify_all();
                        return Err(failure);
                    }
                }
            }
        };
        Ok(session)
    }

    /// `lease database`: a clean session from the grant's pool, opening one within its limits
    /// when no idle session of this database and mode exists. No application SQL runs.
    pub fn database_lease(
        &self,
        grant: Grant,
        wait: EffectiveWait,
        cancellation: &Cancellation,
        task: TaskId,
        b: &mut files::Budget<'_>,
    ) -> Result<ResourceRef, DatabaseFailure> {
        let operation = DatabaseOperation::Acquire;
        let state = self.database_state(grant, operation)?;
        let refuse = |issue| Err(DatabaseFailure::new(operation, issue));
        let (name, create) = match (&state.selected, state.policy.single()) {
            (Some((name, create)), _) => (name.clone(), *create),
            (None, Some(name)) => (name.to_owned(), false),
            (None, None) => return refuse(DatabaseIssue::Denied),
        };
        let table_grant = self.database_table_grant(grant)?;
        b.active = self
            .file_active(grant, Kind::Database)
            .map_err(|_| DatabaseFailure::new(operation, DatabaseIssue::Denied))?;
        let reservation =
            self.database_reserve(table_grant, "Rava.Database.Lease", task, b, operation)?;
        let session = self.database_session(
            &state,
            name,
            create,
            wait,
            cancellation,
            &b.active,
            operation,
        )?;
        let pool = state.pool.clone();
        let held = Held {
            active: b.active.clone(),
            session: Some(session),
            pool,
            table_grant: Some(table_grant),
            limits: QueryLimits {
                rows: state.policy.limits.rows,
                result_bytes: state.policy.limits.result_bytes,
            },
            guard: self.database_guard(),
        };
        self.database_publish(reservation, task, held, operation)
    }

    /// Run `work` on the session a lease or cursor holds. The resource is consumed. On success
    /// the session goes on in a fresh resource of `next` kind (none for a settled session); on
    /// failure it is closed, which rolls back what it had open, and the failure keeps the best
    /// observed commitment.
    #[allow(clippy::too_many_arguments)]
    fn database_step<T>(
        &self,
        token: ResourceRef,
        kind: &str,
        next: Option<&str>,
        operation: DatabaseOperation,
        task: TaskId,
        b: &mut files::Budget<'_>,
        work: impl FnOnce(
            &mut Session,
            QueryLimits,
            &Pool,
            &[Arc<AtomicBool>],
        ) -> Result<T, DatabaseFailure>,
    ) -> Result<(Option<ResourceRef>, T), DatabaseFailure> {
        let mut held = self.database_take(token, task, kind, operation)?;
        let reservation = match next {
            Some(next) => {
                let table_grant = held
                    .table_grant
                    .ok_or_else(|| DatabaseFailure::new(operation, DatabaseIssue::InvalidState))?;
                Some(self.database_reserve(table_grant, next, task, b, operation)?)
            }
            None => None,
        };
        let session = held
            .session
            .as_mut()
            .ok_or_else(|| DatabaseFailure::new(operation, DatabaseIssue::InvalidState))?;
        let value = match work(session, held.limits, &held.pool, &held.active) {
            Ok(value) => value,
            Err(mut failure) => {
                // The session is discarded: an open transaction is rolled back and each cleanup
                // failure is kept beside the primary reason. Inside a transaction the failure
                // reports what became of the whole transaction, even when this statement was
                // never submitted.
                let open = session.transaction == Commitment::InTransaction;
                let (transaction, cleanup) = held.discard();
                if open && failure.commitment != Commitment::RolledBack {
                    failure.commitment = transaction;
                }
                failure.cleanup.extend(cleanup.into_iter().take(3));
                return Err(failure);
            }
        };
        let published = match reservation {
            Some(reservation) => Some(self.database_publish(reservation, task, held, operation)?),
            None => None,
        };
        Ok((published, value))
    }

    fn database_guard(&self) -> Option<(crate::process_guard::ProcessGuard, Duration)> {
        self.io_work()
            .map(|policy| (policy.process_guard.clone(), policy.cleanup_grace))
    }

    fn database_deadline(
        wait: EffectiveWait,
        operation: DatabaseOperation,
    ) -> Result<Instant, DatabaseFailure> {
        deadline(wait).ok_or_else(|| DatabaseFailure::new(operation, DatabaseIssue::WouldBlock))
    }

    fn database_admit(
        held_pool: &Pool,
        operation: DatabaseOperation,
    ) -> Result<(), DatabaseFailure> {
        if held_pool.operations.charge(1) {
            Ok(())
        } else {
            Err(DatabaseFailure::new(
                operation,
                DatabaseIssue::LimitExceeded(DatabaseLimit::Work),
            ))
        }
    }

    /// `execute statement`: one rowless statement; the lease goes on in a fresh lease.
    #[allow(clippy::too_many_arguments)]
    pub fn database_execute(
        &self,
        lease: ResourceRef,
        statement: Statement,
        wait: EffectiveWait,
        cancellation: &Cancellation,
        task: TaskId,
        b: &mut files::Budget<'_>,
    ) -> Result<(ResourceRef, CommandReceipt), DatabaseFailure> {
        let operation = DatabaseOperation::Execute;
        let (lease, receipt) = self.database_step(
            lease,
            "Rava.Database.Lease",
            Some("Rava.Database.Lease"),
            operation,
            task,
            b,
            |session, _, pool, active| {
                let at = Self::database_deadline(wait, operation)?;
                Self::database_admit(pool, operation)?;
                session.execute(statement, at, &|| {
                    cancellation.is_cancelled() || revoked(active)
                })
            },
        )?;
        Ok((lease.expect("a successor lease"), receipt))
    }

    /// `query rows`: start a statement with result columns; its rows come through a cursor.
    #[allow(clippy::too_many_arguments)]
    pub fn database_query(
        &self,
        lease: ResourceRef,
        statement: Statement,
        wait: EffectiveWait,
        cancellation: &Cancellation,
        task: TaskId,
        b: &mut files::Budget<'_>,
    ) -> Result<ResourceRef, DatabaseFailure> {
        let operation = DatabaseOperation::Query;
        let (cursor, ()) = self.database_step(
            lease,
            "Rava.Database.Lease",
            Some("Rava.Database.Cursor"),
            operation,
            task,
            b,
            |session, limits, pool, active| {
                let at = Self::database_deadline(wait, operation)?;
                Self::database_admit(pool, operation)?;
                session.query(statement, limits, at, &|| {
                    cancellation.is_cancelled() || revoked(active)
                })
            },
        )?;
        Ok(cursor.expect("a cursor"))
    }

    /// `next row`: the next row, or absent at the end; the cursor goes on in a fresh cursor.
    pub fn database_next(
        &self,
        cursor: ResourceRef,
        wait: EffectiveWait,
        cancellation: &Cancellation,
        task: TaskId,
        b: &mut files::Budget<'_>,
    ) -> Result<(ResourceRef, Option<Row>), DatabaseFailure> {
        let operation = DatabaseOperation::Next;
        let (cursor, row) = self.database_step(
            cursor,
            "Rava.Database.Cursor",
            Some("Rava.Database.Cursor"),
            operation,
            task,
            b,
            |session, _, _, active| {
                let at = Self::database_deadline(wait, operation)?;
                session.next(at, &|| cancellation.is_cancelled() || revoked(active))
            },
        )?;
        Ok((cursor.expect("a successor cursor"), row))
    }

    /// `finish rows`: drain what is left, complete the statement and return the lease.
    pub fn database_finish(
        &self,
        cursor: ResourceRef,
        wait: EffectiveWait,
        cancellation: &Cancellation,
        task: TaskId,
        b: &mut files::Budget<'_>,
    ) -> Result<(ResourceRef, CommandReceipt), DatabaseFailure> {
        let operation = DatabaseOperation::Finish;
        let (lease, receipt) = self.database_step(
            cursor,
            "Rava.Database.Cursor",
            Some("Rava.Database.Lease"),
            operation,
            task,
            b,
            |session, _, _, active| {
                let at = Self::database_deadline(wait, operation)?;
                session.finish(at, &|| cancellation.is_cancelled() || revoked(active))
            },
        )?;
        Ok((lease.expect("a lease"), receipt))
    }

    /// `abandon rows`: stop the statement, roll back and discard the session.
    pub fn database_abandon(
        &self,
        cursor: ResourceRef,
        task: TaskId,
    ) -> Result<CloseReceipt, DatabaseFailure> {
        let operation = DatabaseOperation::Abandon;
        let mut held = self.database_take(cursor, task, "Rava.Database.Cursor", operation)?;
        let (transaction, cleanup) = held.discard();
        // Abandoning never completes the statement, so its own transaction is rolled back.
        let transaction = match transaction {
            Commitment::Unknown | Commitment::RolledBack => transaction,
            _ => Commitment::RolledBack,
        };
        closed(operation, false, transaction, cleanup)
    }

    /// `begin transaction`: SQLite admits Serializable only, deferred when read-only and
    /// immediate otherwise.
    #[allow(clippy::too_many_arguments)]
    pub fn database_begin(
        &self,
        lease: ResourceRef,
        options: TransactionOptions,
        wait: EffectiveWait,
        cancellation: &Cancellation,
        task: TaskId,
        b: &mut files::Budget<'_>,
    ) -> Result<ResourceRef, DatabaseFailure> {
        let operation = DatabaseOperation::Begin;
        let (lease, ()) = self.database_step(
            lease,
            "Rava.Database.Lease",
            Some("Rava.Database.Lease"),
            operation,
            task,
            b,
            |session, _, _, active| {
                if options.isolation != Isolation::Serializable {
                    return Err(DatabaseFailure::new(
                        operation,
                        DatabaseIssue::UnsupportedStatement,
                    ));
                }
                if session.transaction == Commitment::InTransaction {
                    return Err(DatabaseFailure::new(operation, DatabaseIssue::InvalidState));
                }
                let at = Self::database_deadline(wait, operation)?;
                session.begin(options.read_only, at, &|| {
                    cancellation.is_cancelled() || revoked(active)
                })
            },
        )?;
        Ok(lease.expect("a lease"))
    }

    /// `commit transaction` and `rollback transaction`.
    pub fn database_end_transaction(
        &self,
        lease: ResourceRef,
        commit: bool,
        wait: EffectiveWait,
        cancellation: &Cancellation,
        task: TaskId,
        b: &mut files::Budget<'_>,
    ) -> Result<(ResourceRef, CommandReceipt), DatabaseFailure> {
        let operation = if commit {
            DatabaseOperation::Commit
        } else {
            DatabaseOperation::Rollback
        };
        let (lease, receipt) = self.database_step(
            lease,
            "Rava.Database.Lease",
            Some("Rava.Database.Lease"),
            operation,
            task,
            b,
            |session, _, _, active| {
                if session.transaction != Commitment::InTransaction {
                    return Err(DatabaseFailure::new(operation, DatabaseIssue::InvalidState));
                }
                let at = Self::database_deadline(wait, operation)?;
                if commit {
                    session.commit(at, &|| cancellation.is_cancelled() || revoked(active))
                } else {
                    session.rollback(at, &|| cancellation.is_cancelled() || revoked(active))
                }
            },
        )?;
        Ok((lease.expect("a lease"), receipt))
    }

    /// `release database`: an idle lease returns to its pool; an active transaction is
    /// `InvalidState` and is rolled back, never committed.
    pub fn database_release(
        &self,
        lease: ResourceRef,
        task: TaskId,
    ) -> Result<CloseReceipt, DatabaseFailure> {
        let operation = DatabaseOperation::Release;
        let mut held = self.database_take(lease, task, "Rava.Database.Lease", operation)?;
        let transaction = held
            .session
            .as_ref()
            .map_or(Commitment::Unknown, |session| session.transaction);
        if transaction == Commitment::InTransaction {
            let (commitment, cleanup) = held.discard();
            return Err(DatabaseFailure {
                commitment,
                cleanup,
                ..DatabaseFailure::new(operation, DatabaseIssue::InvalidState)
            });
        }
        let (reused, transaction, cleanup) = held.settle(true);
        closed(operation, reused, transaction, cleanup)
    }

    /// `close database`: available after revocation and cancellation; an open transaction
    /// rolls back and the session is discarded.
    pub fn database_close(
        &self,
        lease: ResourceRef,
        task: TaskId,
    ) -> Result<CloseReceipt, DatabaseFailure> {
        let operation = DatabaseOperation::Close;
        let mut held = self.database_take(lease, task, "Rava.Database.Lease", operation)?;
        let (transaction, cleanup) = held.discard();
        closed(operation, false, transaction, cleanup)
    }

    /// `migration status` and `apply migrations`: the plan is checked first, then a session
    /// with the `migrate` right runs the journal work and, for `apply`, the pending steps.
    pub fn database_migrate(
        &self,
        grant: Grant,
        plan: migrations::MigrationPlan,
        apply: bool,
        wait: EffectiveWait,
        cancellation: &Cancellation,
    ) -> Result<
        Result<migrations::MigrationStatus, migrations::MigrationReport>,
        migrations::MigrationFailure,
    > {
        use migrations::{MigrationFailure, MigrationIssue};
        let operation = DatabaseOperation::Migrate;
        let failed = |failure: DatabaseFailure| {
            MigrationFailure::of(MigrationIssue::Database(Box::new(failure)))
        };
        migrations::validate(&plan)?;
        let state = self.database_state(grant, operation).map_err(failed)?;
        if !state.policy.actions.migrate {
            return Err(failed(DatabaseFailure::new(
                operation,
                DatabaseIssue::Denied,
            )));
        }
        let (name, create) = match (&state.selected, state.policy.single()) {
            (Some((name, create)), _) => (name.clone(), *create),
            (None, Some(name)) => (name.to_owned(), false),
            (None, None) => {
                return Err(failed(DatabaseFailure::new(
                    operation,
                    DatabaseIssue::Denied,
                )));
            }
        };
        let active = self
            .file_active(grant, Kind::Database)
            .map_err(|_| failed(DatabaseFailure::new(operation, DatabaseIssue::Denied)))?;
        let session = self
            .database_session(&state, name, create, wait, cancellation, &active, operation)
            .map_err(failed)?;
        let mut held = Held {
            active,
            session: Some(session),
            pool: state.pool.clone(),
            table_grant: None,
            limits: QueryLimits {
                rows: None,
                result_bytes: None,
            },
            guard: self.database_guard(),
        };
        let stop = || cancellation.is_cancelled() || revoked(&held.active);
        let at = deadline(wait).unwrap_or_else(Instant::now);
        let session = held.session.as_mut().expect("a session");
        let result = session
            .migrate(at, &stop, move |migrator| {
                if apply {
                    migrations::apply(migrator, &plan).map(Err)
                } else {
                    migrations::status(migrator, &plan).map(Ok)
                }
            })
            .map_err(failed)?;
        // A migration session is never reused: it ran with the host's own rights.
        let _ = held.settle(false);
        result
    }
}
