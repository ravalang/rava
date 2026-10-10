//! Structured finite batches with shared authority, ordered settlement and task-local permits.
use crate::transport::Cancellation;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Copy, Debug)]
pub struct TaskLimits {
    pub jobs: usize,
    pub resident_workers: usize,
    pub depth: usize,
    pub transfer_bytes: usize,
    pub stack_bytes: usize,
    pub cleanup_steps: usize,
}
impl Default for TaskLimits {
    fn default() -> Self {
        Self {
            jobs: 65_536,
            resident_workers: 64,
            depth: 32,
            transfer_bytes: 64 * 1024 * 1024,
            stack_bytes: 4 * 1024 * 1024,
            cleanup_steps: 4096,
        }
    }
}
impl TaskLimits {
    pub fn from_lookup(
        mut lookup: impl FnMut(
            &str,
            u64,
        ) -> Result<
            u64,
            rava_source::diagnostic::configuration::ConfigurationError,
        >,
    ) -> Result<Self, rava_source::diagnostic::configuration::ConfigurationError> {
        use rava_source::diagnostic::configuration::{self as c, Origin};
        let mut value = Self::default();
        for (name, field, minimum) in [
            ("RAVA_MAX_TASK_JOBS", &mut value.jobs, 1),
            (
                "RAVA_MAX_TASK_RESIDENT_WORKERS",
                &mut value.resident_workers,
                1,
            ),
            ("RAVA_MAX_TASK_DEPTH", &mut value.depth, 1),
            ("RAVA_MAX_TASK_TRANSFER_BYTES", &mut value.transfer_bytes, 1),
            (
                "RAVA_MAX_TASK_STACK_BYTES",
                &mut value.stack_bytes,
                1024 * 1024,
            ),
            ("RAVA_MAX_TASK_CLEANUP_STEPS", &mut value.cleanup_steps, 1),
        ] {
            let default = *field as u64;
            let n = lookup(name, default)?;
            *field = c::bounded(name, n, minimum, usize::MAX as u64, Origin::Environment)
                .map_err(|e| e.with_default(default))? as usize;
        }
        Ok(value)
    }
}
#[derive(Debug, Default)]
struct Capacity {
    active: usize,
    resident: usize,
    peak: usize,
}
#[derive(Debug)]
pub struct TaskAuthority {
    maximum: usize,
    capacity: Mutex<Capacity>,
    changed: Condvar,
    revoked: Cancellation,
    #[cfg(test)]
    spawn_after: AtomicUsize,
}
impl TaskAuthority {
    pub fn new(maximum: usize) -> Result<Arc<Self>, crate::HostError> {
        if maximum == 0 {
            return Err(rava_services::configuration::ConfigError::bounds(
                "maximum_tasks",
                1,
                usize::MAX as u64,
                Some(0),
            )
            .into());
        }
        Ok(Arc::new(Self {
            maximum,
            capacity: Mutex::default(),
            changed: Condvar::new(),
            revoked: Cancellation::default(),
            #[cfg(test)]
            spawn_after: AtomicUsize::new(usize::MAX),
        }))
    }
    pub fn maximum(&self) -> usize {
        self.maximum
    }
    pub fn is_revoked(&self) -> bool {
        self.revoked.is_cancelled()
    }
    /// The authority's revocation, which a work scope links to its own
    /// cancellation (Design 112, increment 4).
    pub fn revocation(&self) -> Cancellation {
        self.revoked.clone()
    }
    /// Reserve `count` resident slots for a work scope, or none when they
    /// would exceed `limit`; the slots return when the reservation drops.
    pub fn reserve_residents(self: &Arc<Self>, count: usize, limit: usize) -> Option<Residents> {
        let mut c = self.capacity.lock().unwrap_or_else(|e| e.into_inner());
        if c.resident.checked_add(count).is_none_or(|n| n > limit) {
            return None;
        }
        c.resident += count;
        Some(Residents {
            authority: self.clone(),
            count,
        })
    }
    pub fn revoke(&self) {
        self.revoked.cancel();
        self.changed.notify_all();
    }
    pub fn active(&self) -> usize {
        self.capacity
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active
    }
    pub fn resident(&self) -> usize {
        self.capacity
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .resident
    }
    pub fn peak(&self) -> usize {
        self.capacity.lock().unwrap_or_else(|e| e.into_inner()).peak
    }
    fn acquire(
        self: &Arc<Self>,
        cancellation: &Cancellation,
        stopped: &AtomicBool,
    ) -> Option<Arc<Lease>> {
        let mut c = self.capacity.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.is_revoked() || cancellation.is_cancelled() || stopped.load(Ordering::Acquire) {
                return None;
            }
            if c.active < self.maximum {
                c.active += 1;
                c.peak = c.peak.max(c.active);
                return Some(Arc::new(Lease {
                    authority: self.clone(),
                    held: AtomicBool::new(true),
                }));
            }
            c = self
                .changed
                .wait_timeout(c, Duration::from_millis(2))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}
#[derive(Clone, Debug)]
pub struct TaskRevoker(Arc<TaskAuthority>);
impl TaskRevoker {
    pub fn revoke(&self) {
        self.0.revoke();
    }
}
impl From<Arc<TaskAuthority>> for TaskRevoker {
    fn from(value: Arc<TaskAuthority>) -> Self {
        Self(value)
    }
}
#[derive(Debug)]
struct Lease {
    authority: Arc<TaskAuthority>,
    held: AtomicBool,
}
impl Lease {
    fn suspend(&self) {
        let mut c = self
            .authority
            .capacity
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.held.swap(false, Ordering::AcqRel) {
            c.active -= 1;
            self.authority.changed.notify_all();
        }
    }
    fn resume(&self) {
        let mut c = self
            .authority
            .capacity
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        loop {
            if self.held.load(Ordering::Acquire) {
                return;
            }
            if c.active < self.authority.maximum {
                self.held.store(true, Ordering::Release);
                c.active += 1;
                c.peak = c.peak.max(c.active);
                return;
            }
            c = self
                .authority
                .changed
                .wait(c)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.suspend();
    }
}
#[derive(Debug)]
pub struct Suspension(Option<Arc<Lease>>);
impl Drop for Suspension {
    fn drop(&mut self) {
        if let Some(lease) = self.0.take() {
            lease.resume();
        }
    }
}
static TASK_ID: AtomicU64 = AtomicU64::new(2);
fn next_task_id(counter: &AtomicU64) -> Option<u64> {
    counter
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(1))
        .ok()
}
#[derive(Clone, Debug)]
pub struct TaskContext {
    id: u64,
    depth: usize,
    cancel: Cancellation,
    lease: Arc<Lease>,
    external: Arc<AtomicBool>,
    external_parents: Arc<[Arc<AtomicBool>]>,
    cleanup: Arc<AtomicUsize>,
    cleanup_limit: usize,
}
impl TaskContext {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn depth(&self) -> usize {
        self.depth
    }
    pub fn cancellation(&self) -> Cancellation {
        self.cancel.clone()
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
    pub fn external_started(&self) {
        self.external.store(true, Ordering::Release);
        for parent in self.external_parents.iter() {
            parent.store(true, Ordering::Release);
        }
    }
    pub fn may_have_external_effects(&self) -> bool {
        self.external.load(Ordering::Acquire)
    }
    pub fn checkpoint(&self) -> bool {
        !self.is_cancelled() || self.cleanup.fetch_add(1, Ordering::AcqRel) < self.cleanup_limit
    }
    pub fn suspend(&self) -> Suspension {
        self.lease.suspend();
        Suspension(Some(self.lease.clone()))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    CollectAll,
    UntilImperfect,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    Completed,
    Imperfect(usize),
    InvalidLimit,
    AdmissionDenied,
    Cancelled,
    HostInterruption(&'static str),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Admitted,
    Settled,
    CancellationRequested,
    CancellationAcknowledged,
    Interrupted,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub sequence: usize,
    pub index: usize,
    pub kind: EventKind,
}
#[derive(Debug)]
pub enum Completion<T> {
    Settled {
        value: T,
        imperfect: bool,
    },
    Interrupted {
        diagnostic: &'static str,
        external: bool,
        cancelled: bool,
    },
}
#[derive(Debug)]
pub struct Batch<T> {
    pub total: usize,
    pub stop: Stop,
    pub results: Vec<Option<Completion<T>>>,
    pub events: Vec<Event>,
}
impl<T> Batch<T> {
    fn denied(count: usize, stop: Stop) -> Self {
        Self {
            total: count,
            stop,
            results: vec![],
            events: vec![],
        }
    }
}
struct State<T> {
    next: usize,
    stop: Stop,
    results: Vec<Option<Completion<T>>>,
    events: Vec<Event>,
}
impl<T> State<T> {
    fn event(&mut self, index: usize, kind: EventKind) {
        self.events.push(Event {
            sequence: self.events.len(),
            index,
            kind,
        });
    }
}
/// Resident worker slots held for a batch or a work scope.
#[derive(Debug)]
pub struct Residents {
    authority: Arc<TaskAuthority>,
    count: usize,
}
impl Drop for Residents {
    fn drop(&mut self) {
        let mut c = self
            .authority
            .capacity
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        c.resident -= self.count;
        self.authority.changed.notify_all();
    }
}
/// All worker threads are joined before this function returns. The callback receives a
/// separate task context; it never runs under the admission/settlement mutex.
pub fn run<T: Send, F: Fn(usize, TaskContext) -> Completion<T> + Sync>(
    authority: Arc<TaskAuthority>,
    count: usize,
    maximum: usize,
    policy: Policy,
    limits: TaskLimits,
    parent: Option<&TaskContext>,
    callback: F,
) -> Batch<T> {
    run_with_cancellation(
        authority, count, maximum, policy, limits, parent, None, callback,
    )
}
/// Link an explicitly owned execution cancellation into admission and all child
/// contexts. Existing callers retain their ordinary task cancellation behavior.
#[expect(
    clippy::too_many_arguments,
    reason = "task admission keeps each checked limit and cancellation source explicit"
)]
pub fn run_with_cancellation<T: Send, F: Fn(usize, TaskContext) -> Completion<T> + Sync>(
    authority: Arc<TaskAuthority>,
    count: usize,
    maximum: usize,
    policy: Policy,
    limits: TaskLimits,
    parent: Option<&TaskContext>,
    execution: Option<&Cancellation>,
    callback: F,
) -> Batch<T> {
    if maximum == 0 {
        return Batch::denied(count, Stop::InvalidLimit);
    }
    let depth = parent.map_or(1, |p| p.depth + 1);
    if count > limits.jobs
        || maximum > authority.maximum
        || authority.is_revoked()
        || depth > limits.depth
        || limits.stack_bytes < 1024 * 1024
    {
        return Batch::denied(count, Stop::AdmissionDenied);
    }
    if count == 0 {
        return Batch::denied(0, Stop::Completed);
    }
    if execution.is_some_and(Cancellation::is_cancelled) {
        return Batch::denied(count, Stop::Cancelled);
    }
    let workers = maximum.min(count);
    let residents = {
        let mut c = authority.capacity.lock().unwrap_or_else(|e| e.into_inner());
        if c.resident
            .checked_add(workers)
            .is_none_or(|n| n > limits.resident_workers)
        {
            return Batch::denied(count, Stop::AdmissionDenied);
        }
        c.resident += workers;
        Residents {
            authority: authority.clone(),
            count: workers,
        }
    };
    let mut results = Vec::new();
    let mut events = Vec::new();
    if results.try_reserve_exact(count).is_err()
        || count
            .checked_mul(5)
            .is_none_or(|n| events.try_reserve_exact(n).is_err())
    {
        return Batch::denied(count, Stop::AdmissionDenied);
    }
    results.resize_with(count, || None);
    let mut parents = parent.map_or_else(
        || vec![authority.revoked.clone()],
        |p| vec![authority.revoked.clone(), p.cancel.clone()],
    );
    if let Some(execution) = execution {
        parents.push(execution.clone());
    }
    let cancellation = Cancellation::linked(parents);
    let stopped = AtomicBool::new(false);
    let state = Mutex::new(State {
        next: 0,
        stop: Stop::Completed,
        results,
        events,
    });
    let startup = (Mutex::new(false), Condvar::new());
    let _suspension = parent.map(TaskContext::suspend);
    std::thread::scope(|scope| {
        for worker_index in 0..workers {
            #[cfg(test)]
            if worker_index >= authority.spawn_after.load(Ordering::Acquire) {
                state.lock().unwrap_or_else(|e| e.into_inner()).stop =
                    Stop::HostInterruption("task-worker-unavailable");
                stopped.store(true, Ordering::Release);
                break;
            }
            #[cfg(not(test))]
            let _ = worker_index;
            let callback = &callback;
            let state = &state;
            let stopped = &stopped;
            let startup = &startup;
            let cancellation = cancellation.clone();
            let authority = authority.clone();
            let worker = std::thread::Builder::new()
                .name("rava-task".into())
                .stack_size(limits.stack_bytes)
                .spawn_scoped(scope, move || {
                    let mut ready = startup.0.lock().unwrap_or_else(|e| e.into_inner());
                    while !*ready {
                        ready = startup.1.wait(ready).unwrap_or_else(|e| e.into_inner());
                    }
                    drop(ready);
                    loop {
                        if stopped.load(Ordering::Acquire) || cancellation.is_cancelled() {
                            break;
                        }
                        if state.lock().unwrap_or_else(|e| e.into_inner()).next >= count {
                            break;
                        }
                        let Some(lease) = authority.acquire(&cancellation, stopped) else {
                            break;
                        };
                        let index = {
                            let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                            if state.next >= count
                                || stopped.load(Ordering::Acquire)
                                || cancellation.is_cancelled()
                            {
                                break;
                            }
                            let index = state.next;
                            state.next += 1;
                            state.event(index, EventKind::Admitted);
                            index
                        };
                        let id = match next_task_id(&TASK_ID) {
                            Some(id) => id,
                            None => {
                                let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                                state.results[index] = Some(Completion::Interrupted {
                                    diagnostic: "task-identity-exhausted",
                                    external: false,
                                    cancelled: false,
                                });
                                state.event(index, EventKind::Interrupted);
                                state.stop = Stop::HostInterruption("task-identity-exhausted");
                                stopped.store(true, Ordering::Release);
                                cancellation.cancel();
                                authority.changed.notify_all();
                                break;
                            }
                        };
                        let context = TaskContext {
                            id,
                            depth,
                            cancel: cancellation.clone(),
                            lease,
                            external: Arc::default(),
                            external_parents: parent.map_or_else(
                                || Arc::from([]),
                                |p| {
                                    std::iter::once(p.external.clone())
                                        .chain(p.external_parents.iter().cloned())
                                        .collect::<Vec<_>>()
                                        .into()
                                },
                            ),
                            cleanup: Arc::default(),
                            cleanup_limit: limits.cleanup_steps,
                        };
                        let completion = match catch_unwind(AssertUnwindSafe(|| {
                            callback(index, context.clone())
                        })) {
                            Ok(c) => c,
                            Err(_) => Completion::Interrupted {
                                diagnostic: "task-panic",
                                external: context.may_have_external_effects(),
                                cancelled: context.is_cancelled(),
                            },
                        };
                        let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                        let was_cancelled = context.is_cancelled();
                        if was_cancelled {
                            state.event(index, EventKind::CancellationRequested);
                        }
                        match &completion {
                            Completion::Settled { imperfect, .. } => {
                                state.event(index, EventKind::Settled);
                                if *imperfect
                                    && policy == Policy::UntilImperfect
                                    && state.stop == Stop::Completed
                                {
                                    state.stop = Stop::Imperfect(index);
                                    stopped.store(true, Ordering::Release);
                                    authority.changed.notify_all();
                                }
                            }
                            Completion::Interrupted {
                                diagnostic,
                                cancelled,
                                ..
                            } => {
                                state.event(index, EventKind::Interrupted);
                                if !*cancelled {
                                    if !matches!(state.stop, Stop::HostInterruption(_)) {
                                        state.stop = Stop::HostInterruption(diagnostic);
                                    }
                                    stopped.store(true, Ordering::Release);
                                    cancellation.cancel();
                                    authority.changed.notify_all();
                                } else {
                                    cancellation.cancel();
                                    stopped.store(true, Ordering::Release);
                                    authority.changed.notify_all();
                                }
                            }
                        }
                        if was_cancelled {
                            state.event(index, EventKind::CancellationAcknowledged);
                        }
                        state.results[index] = Some(completion);
                    }
                });
            if worker.is_err() {
                let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                state.stop = Stop::HostInterruption("task-worker-unavailable");
                stopped.store(true, Ordering::Release);
                break;
            }
        }
        *startup.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
        startup.1.notify_all();
    });
    let mut state = state.into_inner().unwrap_or_else(|e| e.into_inner());
    if cancellation.is_cancelled() && !matches!(state.stop, Stop::HostInterruption(_)) {
        state.stop = Stop::Cancelled;
    }
    drop(residents);
    Batch {
        total: count,
        stop: state.stop,
        results: state.results,
        events: state.events,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spawn_failure_joins_started_threads_without_admitting_callbacks() {
        for fail_after in [0, 1, 2] {
            let authority = TaskAuthority::new(3).unwrap();
            authority.spawn_after.store(fail_after, Ordering::Release);
            let calls = AtomicUsize::new(0);
            let result = run(
                authority.clone(),
                6,
                3,
                Policy::CollectAll,
                TaskLimits::default(),
                None,
                |_, _| {
                    calls.fetch_add(1, Ordering::Relaxed);
                    Completion::Settled {
                        value: (),
                        imperfect: false,
                    }
                },
            );
            assert_eq!(
                result.stop,
                Stop::HostInterruption("task-worker-unavailable")
            );
            assert_eq!(calls.load(Ordering::Relaxed), 0);
            assert!(result.results.iter().all(Option::is_none));
            assert!(result.events.is_empty());
            assert_eq!(authority.active(), 0);
            assert_eq!(authority.resident(), 0);
        }
    }
    #[test]
    fn execution_cancellation_stops_admission_and_reaches_worker_context() {
        let authority = TaskAuthority::new(1).unwrap();
        let token = Cancellation::default();
        token.cancel();
        let denied = run_with_cancellation(
            authority.clone(),
            1,
            1,
            Policy::CollectAll,
            TaskLimits::default(),
            None,
            Some(&token),
            |_, _| -> Completion<()> { panic!("cancelled work admitted") },
        );
        assert_eq!(denied.stop, Stop::Cancelled);
        assert!(denied.results.is_empty());
        let token = Cancellation::default();
        let batch = run_with_cancellation(
            authority.clone(),
            1,
            1,
            Policy::CollectAll,
            TaskLimits {
                cleanup_steps: 1,
                ..TaskLimits::default()
            },
            None,
            Some(&token),
            |_, context| {
                assert!(!context.cancellation().is_cancelled());
                token.cancel();
                assert!(context.cancellation().is_cancelled());
                assert!(context.checkpoint());
                assert!(!context.checkpoint());
                Completion::<()>::Interrupted {
                    diagnostic: "cancelled",
                    external: false,
                    cancelled: true,
                }
            },
        );
        assert_eq!(batch.stop, Stop::Cancelled);
        assert_eq!(authority.active(), 0);
        assert_eq!(authority.resident(), 0);
    }
    #[test]
    fn identifiers_never_wrap_or_reuse_root_identity() {
        let ids = AtomicU64::new(u64::MAX - 1);
        assert_eq!(next_task_id(&ids), Some(u64::MAX - 1));
        assert_eq!(next_task_id(&ids), None);
        assert_eq!(next_task_id(&ids), None);
    }
    #[test]
    fn descendant_external_work_marks_suspended_parent() {
        let authority = TaskAuthority::new(1).unwrap();
        let result = run(
            authority.clone(),
            1,
            1,
            Policy::CollectAll,
            TaskLimits::default(),
            None,
            |_, context| {
                assert!(!context.may_have_external_effects());
                let child = run(
                    authority.clone(),
                    1,
                    1,
                    Policy::CollectAll,
                    TaskLimits::default(),
                    Some(&context),
                    |_, child| {
                        child.external_started();
                        Completion::Settled {
                            value: (),
                            imperfect: false,
                        }
                    },
                );
                assert_eq!(child.stop, Stop::Completed);
                assert!(context.may_have_external_effects());
                Completion::Settled {
                    value: (),
                    imperfect: false,
                }
            },
        );
        assert_eq!(result.stop, Stop::Completed);
    }
}
