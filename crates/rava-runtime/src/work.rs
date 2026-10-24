//! `Rava.Work` on both engines (Design 63, sections 5 and 6; Design 112, WP06
//! increment 4). `run workers` validates the plan, admits every worker on its
//! own thread and runtime with fresh Ports, and settles the scope; the channel
//! operations move checked transfer snapshots through the host's channels.
use super::*;
use num_traits::ToPrimitive;
use rava_host::work::{
    self as host_work, ChannelIssue, ChannelPlan, EventKind, PlanIssue, Ports, Scope, WorkerPlan,
};
use rava_host::{EffectiveWait, Kind, Wait};
use std::sync::{
    Condvar, Mutex,
    atomic::{AtomicU64, AtomicUsize, Ordering},
};

/// A queued message: the sender's snapshot and the root it was taken from.
pub(super) struct WorkMessage {
    snapshot: task_transfer::Snapshot,
    root: u64,
}

/// The Ports a worker runtime holds, with the handle its Rava value carries.
pub(super) struct HeldPorts {
    handle: u64,
    ports: Ports<WorkMessage>,
}
impl std::fmt::Debug for HeldPorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeldPorts")
            .field("handle", &self.handle)
            .finish()
    }
}

/// Handles are never reused within a process, so a stale or copied handle
/// never names another worker's Ports.
static NEXT_PORTS: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug)]
pub struct WorkersCall {
    /// Plans, channels, maximum, wait and authority, with their kinds.
    pub arguments: [(u64, u32); 5],
    pub output: u32,
    /// The dispatcher's parameters: a plan's work closure and its Ports.
    pub closure: u32,
    pub ports: u32,
    /// The dispatcher's result, the closure's Outcome.
    pub callback_result: u32,
}

/// How a worker ended.
enum Ended {
    Unstarted,
    Settled(task_transfer::Snapshot, u64),
    Interrupted(&'static str),
}

/// Why the scope stopped before every worker settled normally.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScopeStop {
    Completed,
    Cancelled,
    DeadlineExceeded,
    HostInterruption(&'static str),
}

/// ChannelIssue cases, in declaration order.
fn channel_case(issue: ChannelIssue) -> usize {
    match issue {
        ChannelIssue::InvalidPort => 0,
        ChannelIssue::WrongDirection => 1,
        ChannelIssue::Finished => 2,
        ChannelIssue::NoReceivers => 3,
        ChannelIssue::TooLarge => 4,
        ChannelIssue::InvalidWait => 5,
        ChannelIssue::WouldBlock => 6,
        ChannelIssue::DeadlineExceeded => 7,
        ChannelIssue::Cancelled => 8,
    }
}

/// Cancel the scope, recording a request for every worker still running.
fn request_cancellation(scope: &Scope<WorkMessage>, ended: &[Mutex<Ended>]) {
    for (index, end) in ended.iter().enumerate() {
        if matches!(
            *end.lock().unwrap_or_else(|e| e.into_inner()),
            Ended::Unstarted
        ) {
            scope.record(index, EventKind::CancellationRequested);
        }
    }
    scope.cancel();
}

impl Runtime {
    /// Up to `limit` elements of a list, and whether more remain.
    fn list_prefix(
        &mut self,
        mut value: u64,
        kind: u32,
        limit: usize,
    ) -> Result<(Vec<u64>, bool), RuntimeError> {
        let (link_kind, element) = self.list_shape(kind)?;
        let mut values = Vec::new();
        loop {
            self.tick()?;
            let node = self.variant(value, kind)?;
            if node.case == 0 {
                return Ok((values, false));
            }
            if values.len() == limit {
                return Ok((values, true));
            }
            let link = node.payload.ok_or(RuntimeError::InvalidKind)?;
            let head = self.project_record(link, link_kind, 0, element)?;
            value = self.project_record(link, link_kind, 1, kind)?;
            values
                .try_reserve(1)
                .map_err(|_| RuntimeError::allocation("plan entries", Some(1)))?;
            values.push(head);
        }
    }

    fn string_list(
        &mut self,
        value: u64,
        kind: u32,
        limit: usize,
    ) -> Result<(Vec<String>, bool), RuntimeError> {
        let (values, more) = self.list_prefix(value, kind, limit)?;
        let names = values
            .into_iter()
            .map(|value| self.get_string(value).map(str::to_owned))
            .collect::<Result<Vec<_>, _>>()?;
        Ok((names, more))
    }

    fn nat(&self, value: u64, kind: u32) -> Result<Option<usize>, RuntimeError> {
        Ok(self.ri(value, kind)?.to_usize())
    }

    /// A source Wait as the host reads it; absent when a duration does not
    /// fit the host's timers.
    pub(super) fn source_wait(&self, value: u64, kind: u32) -> Result<Option<Wait>, RuntimeError> {
        let node = self.variant(value, kind)?;
        Ok(Some(match node.case {
            0 => Wait::Immediate,
            1 => {
                let duration_kind = self.payload_kind(kind, 1)?;
                let payload = node.payload.ok_or(RuntimeError::InvalidKind)?;
                match self.ri(payload, duration_kind)?.to_u128() {
                    Some(nanoseconds) => Wait::For(nanoseconds),
                    None => return Ok(None),
                }
            }
            2 => {
                let deadline_kind = self.payload_kind(kind, 2)?;
                let payload = node.payload.ok_or(RuntimeError::InvalidKind)?;
                let domain = self.get(self.rf(payload, deadline_kind, 0)?)?.to_u64();
                let instant = self.get(self.rf(payload, deadline_kind, 1)?)?.to_u64();
                match (domain, instant) {
                    (Some(domain), Some(instant)) => {
                        Wait::Until(rava_host::Deadline { domain, instant })
                    }
                    _ => return Ok(None),
                }
            }
            3 => Wait::Unbounded,
            _ => return Err(RuntimeError::InvalidKind),
        }))
    }

    fn effective(&self, value: u64, kind: u32) -> Result<Option<EffectiveWait>, RuntimeError> {
        Ok(self
            .source_wait(value, kind)?
            .and_then(|wait| self.host.effective_wait(wait, None).ok()))
    }

    /// The Ports this runtime holds under `handle`; any other handle is an
    /// execution-boundary fault, never a ChannelIssue.
    fn held_ports(
        &mut self,
        value: u64,
        kind: u32,
    ) -> Result<&mut Ports<WorkMessage>, RuntimeError> {
        let handle = self
            .get(self.rf(value, kind, 0)?)?
            .to_u64()
            .ok_or(RuntimeError::InvalidHandle)?;
        match &mut self.work_ports {
            Some(held) if held.handle == handle => Ok(&mut held.ports),
            _ => Err(RuntimeError::InvalidHandle),
        }
    }

    fn channel_issue(&mut self, out: u32, issue: ChannelIssue) -> Result<u64, RuntimeError> {
        let issue_kind = self.payload_kind(out, 1)?;
        let issue = self.new_variant(issue_kind, channel_case(issue), 0, NO_PAYLOAD)?;
        self.tagged(out, 1, issue)
    }

    /// `send item`, `receive item`, `finish sending` and `close ports`.
    pub(super) fn work_operation(
        &mut self,
        code: u32,
        args: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        rava_core::work::validate_operation(
            self,
            code,
            &args.iter().map(|a| a.1).collect::<Vec<_>>(),
            out,
        )
        .map_err(|error| RuntimeError::Verification(Box::new(error)))?;
        self.tick()?;
        match code {
            144 => {
                let [
                    (value, value_kind),
                    (name, _),
                    (ports, ports_kind),
                    (wait, wait_kind),
                ] = args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let name = self.get_string(name)?.to_owned();
                let wait = self.effective(wait, wait_kind)?;
                if let Err(issue) = self.held_ports(ports, ports_kind)?.check_send(&name) {
                    return self.channel_issue(out, issue);
                }
                let snapshot =
                    self.leaving_snapshot(&[(value, value_kind)], self.task_limits.transfer_bytes)?;
                let charge = snapshot.charge;
                let message = WorkMessage {
                    snapshot,
                    root: value,
                };
                match self
                    .held_ports(ports, ports_kind)?
                    .send(&name, message, charge, wait)
                {
                    Ok(sequence) => {
                        let receipt_kind = self.payload_kind(out, 0)?;
                        let sequence = self.natural(
                            self.field_kind(receipt_kind, 0)?,
                            usize::try_from(sequence).map_err(|_| {
                                RuntimeError::budget("message sequence", usize::MAX as u64, None)
                            })?,
                        )?;
                        let receipt = self.build_record(receipt_kind, &[sequence])?;
                        self.tagged(out, 0, receipt)
                    }
                    Err(issue) => self.channel_issue(out, issue),
                }
            }
            145 => {
                let [(name, _), (ports, ports_kind), (wait, wait_kind)] =
                    args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let name = self.get_string(name)?.to_owned();
                let wait = self.effective(wait, wait_kind)?;
                let option_kind = self.payload_kind(out, 0)?;
                let item_kind = self.payload_kind(option_kind, 0)?;
                match self.held_ports(ports, ports_kind)?.receive(&name, wait) {
                    Ok(Some(delivery)) => {
                        let message = delivery.value();
                        let value =
                            self.import_snapshot(&message.snapshot, message.root, item_kind)?;
                        delivery.published();
                        let present = self.tagged(option_kind, 0, value)?;
                        self.tagged(out, 0, present)
                    }
                    Ok(None) => {
                        let absent = self.new_variant(option_kind, 1, 0, NO_PAYLOAD)?;
                        self.tagged(out, 0, absent)
                    }
                    Err(issue) => self.channel_issue(out, issue),
                }
            }
            146 => {
                let [(name, _), (ports, ports_kind)] =
                    args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                let name = self.get_string(name)?.to_owned();
                match self.held_ports(ports, ports_kind)?.finish(&name) {
                    Ok(()) => self.tagged(out, 0, 0),
                    Err(issue) => self.channel_issue(out, issue),
                }
            }
            147 => {
                let [(ports, ports_kind)] =
                    args.try_into().map_err(|_| RuntimeError::InvalidKind)?;
                self.held_ports(ports, ports_kind)?;
                let held = self.work_ports.take().ok_or(RuntimeError::InvalidHandle)?;
                let receipt = held.ports.close();
                let finished = self.natural(
                    self.field_kind(out, 0)?,
                    usize::try_from(receipt.finished_senders).unwrap_or(usize::MAX),
                )?;
                let closed = self.natural(
                    self.field_kind(out, 1)?,
                    usize::try_from(receipt.closed_receivers).unwrap_or(usize::MAX),
                )?;
                self.build_record(out, &[finished, closed])
            }
            _ => Err(RuntimeError::InvalidKind),
        }
    }

    pub fn run_workers<F>(&mut self, call: WorkersCall, execute: F) -> Result<u64, RuntimeError>
    where
        F: Fn(&mut Runtime, u64, u64) -> Result<u64, RuntimeError> + Sync,
    {
        self.collection_transaction(|parent| parent.workers_inner(call, &execute))
    }

    fn work_failure(
        &mut self,
        call: WorkersCall,
        reason: u64,
        progress: Option<u64>,
    ) -> Result<u64, RuntimeError> {
        let failure_kind = self.payload_kind(call.output, 1)?;
        let progress_kind = self.field_kind(failure_kind, 1)?;
        let progress = match progress {
            Some(report) => self.tagged(progress_kind, 0, report)?,
            None => self.new_variant(progress_kind, 1, 0, NO_PAYLOAD)?,
        };
        let failure = self.build_record(failure_kind, &[reason, progress])?;
        self.tagged(call.output, 1, failure)
    }

    /// A WorkStop case by name, with its payload if it has one.
    fn work_stop(
        &mut self,
        call: WorkersCall,
        name: &str,
        payload: u64,
    ) -> Result<u64, RuntimeError> {
        let failure_kind = self.payload_kind(call.output, 1)?;
        let stop_kind = self.field_kind(failure_kind, 0)?;
        let case = self
            .variant_schema(stop_kind)?
            .cases
            .iter()
            .position(|c| c.name == name)
            .ok_or(RuntimeError::InvalidKind)?;
        let payload_kind = self.variant_schema(stop_kind)?.cases[case]
            .payload_kind
            .unwrap_or(NO_PAYLOAD);
        self.new_variant(stop_kind, case, payload, payload_kind)
    }

    fn safe_diagnostic(&mut self, kind: u32, code: &str) -> Result<u64, RuntimeError> {
        let code = self.allocate_string(code.into())?;
        self.build_record(kind, &[code])
    }

    fn plan_issue(&mut self, call: WorkersCall, issue: &PlanIssue) -> Result<u64, RuntimeError> {
        let failure_kind = self.payload_kind(call.output, 1)?;
        let stop_kind = self.field_kind(failure_kind, 0)?;
        let issue_kind = self.payload_kind(stop_kind, 0)?;
        // An Index value of `kind`, at a zero-origin position.
        let index =
            |runtime: &mut Runtime, kind: u32, position: usize| -> Result<u64, RuntimeError> {
                let nat = runtime.natural(runtime.field_kind(kind, 0)?, position)?;
                runtime.build_record(kind, &[nat])
            };
        let (case, payload) = match issue {
            PlanIssue::InvalidMaximum => (0, None),
            PlanIssue::TooManyWorkers => (1, None),
            PlanIssue::TooManyChannels => (2, None),
            PlanIssue::TooManyBindings => (3, None),
            PlanIssue::InvalidName(position)
            | PlanIssue::InvalidCapacity(position)
            | PlanIssue::UnconnectedChannel(position) => {
                let case = match issue {
                    PlanIssue::InvalidName(_) => 4,
                    PlanIssue::InvalidCapacity(_) => 6,
                    _ => 9,
                };
                let kind = self.payload_kind(issue_kind, case)?;
                (case, Some(index(self, kind, *position)?))
            }
            PlanIssue::DuplicateName(first, second) => {
                let pair = self.payload_kind(issue_kind, 5)?;
                let left = index(self, self.field_kind(pair, 0)?, *first)?;
                let right = index(self, self.field_kind(pair, 1)?, *second)?;
                (5, Some(self.build_record(pair, &[left, right])?))
            }
            PlanIssue::UnknownPort(position, name) | PlanIssue::DuplicatePort(position, name) => {
                let case = if matches!(issue, PlanIssue::UnknownPort(..)) {
                    7
                } else {
                    8
                };
                let pair = self.payload_kind(issue_kind, case)?;
                let left = index(self, self.field_kind(pair, 0)?, *position)?;
                let right = self.allocate_string(name.clone())?;
                (case, Some(self.build_record(pair, &[left, right])?))
            }
        };
        let payload_kind = self.variant_schema(issue_kind)?.cases[case]
            .payload_kind
            .unwrap_or(NO_PAYLOAD);
        let issue = self.new_variant(issue_kind, case, payload.unwrap_or(0), payload_kind)?;
        self.work_stop(call, "InvalidPlan", issue)
    }

    fn workers_inner<F>(&mut self, call: WorkersCall, execute: &F) -> Result<u64, RuntimeError>
    where
        F: Fn(&mut Runtime, u64, u64) -> Result<u64, RuntimeError> + Sync,
    {
        let [
            (plans, plans_kind),
            (channels, channels_kind),
            (maximum, maximum_kind),
            (wait, wait_kind),
            (authority, authority_kind),
        ] = call.arguments;
        rava_core::work::validate_workers(
            self,
            &call.arguments.map(|(_, kind)| kind),
            call.output,
            call.closure,
            call.ports,
            call.callback_result,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        if self.effect_frames.last().copied().unwrap_or(0) & rava_core::work::WORK_EFFECTS
            != rava_core::work::WORK_EFFECTS
        {
            return Err(RuntimeError::Host(rava_host::HostError::effects(
                "run workers",
                rava_core::EFFECT_NAMES
                    .iter()
                    .map(|s| (*s).into())
                    .collect(),
                effect_names(self.effect_frames.last().copied().unwrap_or(0)),
            )));
        }
        // Read the plan, stopping one element beyond each bound.
        let plan_kind = self.list_shape(plans_kind)?.1;
        let (plan_values, _) = self.list_prefix(plans, plans_kind, host_work::MAX_WORKERS + 1)?;
        let mut workers = Vec::with_capacity(plan_values.len());
        let mut closures = Vec::with_capacity(plan_values.len());
        let mut bindings = 0usize;
        for value in &plan_values {
            // Beyond a count bound only the count matters: validation stops
            // at the first element past it without reading the rest.
            if plan_values.len() > host_work::MAX_WORKERS || bindings > host_work::MAX_BINDINGS {
                workers.push(WorkerPlan::default());
                continue;
            }
            let sends_kind = self.field_kind(plan_kind, 0)?;
            let receives_kind = self.field_kind(plan_kind, 1)?;
            let sends = self.project_record(*value, plan_kind, 0, sends_kind)?;
            let receives = self.project_record(*value, plan_kind, 1, receives_kind)?;
            let budget = (host_work::MAX_BINDINGS + 1).saturating_sub(bindings);
            let (sends, _) = self.string_list(sends, sends_kind, budget)?;
            bindings += sends.len();
            let budget = (host_work::MAX_BINDINGS + 1).saturating_sub(bindings);
            let (receives, _) = self.string_list(receives, receives_kind, budget)?;
            bindings += receives.len();
            closures.push(self.project_record(*value, plan_kind, 2, call.closure)?);
            workers.push(WorkerPlan { sends, receives });
        }
        let channel_kind = self.list_shape(channels_kind)?.1;
        let (channel_values, _) =
            self.list_prefix(channels, channels_kind, host_work::MAX_CHANNELS + 1)?;
        let mut channel_plans = Vec::with_capacity(channel_values.len());
        for value in channel_values {
            let name =
                self.project_record(value, channel_kind, 0, self.field_kind(channel_kind, 0)?)?;
            let items_kind = self.field_kind(channel_kind, 1)?;
            let bytes_kind = self.field_kind(channel_kind, 2)?;
            let items = self.project_record(value, channel_kind, 1, items_kind)?;
            let bytes = self.project_record(value, channel_kind, 2, bytes_kind)?;
            channel_plans.push(ChannelPlan {
                name: self.get_string(name)?.to_owned(),
                maximum_items: self.nat(items, items_kind)?,
                maximum_bytes: self.nat(bytes, bytes_kind)?,
            });
        }
        let maximum = self.nat(maximum, maximum_kind)?;
        if let Err(issue) = host_work::validate_plan(maximum, &workers, &channel_plans) {
            let reason = self.plan_issue(call, &issue)?;
            return self.work_failure(call, reason, None);
        }
        let maximum = maximum.ok_or(RuntimeError::InvalidKind)?;
        // Authority, then the wait's domain and range, then the empty plan.
        let authority = match self
            .grant_value(authority, authority_kind, Kind::TaskAuthority)
            .and_then(|grant| self.host.task_authority(grant).map_err(RuntimeError::Host))
        {
            Ok(authority) if !authority.is_revoked() && maximum <= authority.maximum() => authority,
            _ => {
                let reason = self.work_stop(call, "AdmissionDenied", 0)?;
                return self.work_failure(call, reason, None);
            }
        };
        let Some(wait) = self.effective(wait, wait_kind)? else {
            let reason = self.work_stop(call, "InvalidWait", 0)?;
            return self.work_failure(call, reason, None);
        };
        if workers.is_empty() {
            let report = self.work_report(call, &[], &[], &[], 0)?;
            return self.tagged(call.output, 0, report);
        }
        let expired = match wait {
            EffectiveWait::Immediate => true,
            EffectiveWait::Until(at) => std::time::Instant::now() >= at,
            EffectiveWait::Unbounded => false,
        };
        let parent_cancellation = self.task_cancellation();
        if parent_cancellation.is_cancelled() {
            let reason = self.work_stop(call, "Cancelled", 0)?;
            return self.work_failure(call, reason, None);
        }
        if expired {
            let reason = self.work_stop(call, "DeadlineExceeded", 0)?;
            return self.work_failure(call, reason, None);
        }
        let policy = self.host.io_work().cloned().ok_or_else(|| {
            RuntimeError::Host(rava_host::HostError::state(
                "run workers",
                "the launcher supplied no I/O and work policy",
                "Install the I/O and work policy before running workers.",
            ))
        })?;
        let limits = self.task_limits;
        let Some(residents) = authority.reserve_residents(workers.len(), limits.resident_workers)
        else {
            let reason = self.work_stop(call, "AdmissionDenied", 0)?;
            return self.work_failure(call, reason, None);
        };
        let remaining = self
            .heap_budget
            .saturating_sub(self.charged_bytes)
            .saturating_sub(self.collection_temporary);
        let roots = closures
            .iter()
            .map(|c| (*c, call.closure))
            .collect::<Vec<_>>();
        let snapshot = match self.snapshot(&roots, limits.transfer_bytes.min(remaining)) {
            Ok(snapshot) => snapshot,
            Err(RuntimeError::Host(_) | RuntimeError::Limit(_)) => {
                let reason = self.work_stop(call, "AdmissionDenied", 0)?;
                return self.work_failure(call, reason, None);
            }
            Err(error) => return Err(error),
        };
        let cancellation = rava_host::transport::Cancellation::linked(vec![
            authority.revocation(),
            parent_cancellation,
        ]);
        let scope = Scope::new(&channel_plans, &workers, maximum, &policy, cancellation);
        let schemas = self.task_schemas();
        let host = Mutex::new(self.host.fork_task().map_err(RuntimeError::Host)?);
        let grants = self.grants.clone();
        let runtime_limits = self.limits;
        let heap = self.heap_budget;
        let budgets = self.budgets;
        let audio = self.audio_limits;
        let images = self.image_limits;
        let services = self.service_limits;
        let result_budget = limits.transfer_bytes.min(remaining);
        let returned_bytes = AtomicUsize::new(0);
        let ended: Vec<Mutex<Ended>> = workers
            .iter()
            .map(|_| Mutex::new(Ended::Unstarted))
            .collect();
        let stop = Mutex::new(ScopeStop::Completed);
        let finished = (Mutex::new(0usize), Condvar::new());
        let count = workers.len();
        std::thread::scope(|threads| {
            // The scope deadline cancels the scope when it passes first.
            if let EffectiveWait::Until(at) = wait {
                let scope = &scope;
                let stop = &stop;
                let finished = &finished;
                let ended = &ended;
                threads.spawn(move || {
                    let mut done = finished.0.lock().unwrap_or_else(|e| e.into_inner());
                    while *done < count {
                        let now = std::time::Instant::now();
                        if now >= at {
                            let mut stop = stop.lock().unwrap_or_else(|e| e.into_inner());
                            if *stop == ScopeStop::Completed {
                                *stop = ScopeStop::DeadlineExceeded;
                            }
                            drop(stop);
                            request_cancellation(scope, ended);
                            return;
                        }
                        done = finished
                            .1
                            .wait_timeout(done, at - now)
                            .unwrap_or_else(|e| e.into_inner())
                            .0;
                    }
                });
            }
            for (index, plan) in workers.iter().enumerate() {
                let scope = &scope;
                let snapshot = &snapshot;
                let schemas = &schemas;
                let host = &host;
                let grants = &grants;
                let ended = &ended;
                let stop = &stop;
                let finished = &finished;
                let returned_bytes = &returned_bytes;
                let closure = closures[index];
                let spawned = std::thread::Builder::new()
                    .name("rava-worker".into())
                    .stack_size(limits.stack_bytes)
                    .spawn_scoped(threads, move || {
                        scope.record(index, EventKind::Admitted);
                        scope.acquire_permit();
                        let mut child = Runtime::with_heap_budget(runtime_limits, heap)
                            .with_budgets(budgets)
                            .with_task_limits(limits);
                        child.audio_limits = audio;
                        child.image_limits = images;
                        child.service_limits = services;
                        child.execution_cancellation = Some(scope.cancellation().clone());
                        child.install_task_schemas(schemas);
                        let result: Result<(task_transfer::Snapshot, u64), RuntimeError> = (|| {
                            child.install_host(
                                host.lock()
                                    .map_err(|_| {
                                        RuntimeError::Host(rava_host::HostError::internal(
                                            "start worker",
                                            "The shared work host lock was poisoned.",
                                        ))
                                    })?
                                    .fork_task()
                                    .map_err(RuntimeError::Host)?,
                                grants.clone(),
                            )?;
                            child.enter()?;
                            let closure = child.import_snapshot(snapshot, closure, call.closure)?;
                            let handle = NEXT_PORTS.fetch_add(1, Ordering::Relaxed);
                            let handle_value = child.allocate(BigInt::from(handle))?;
                            let ports = child.build_record(call.ports, &[handle_value])?;
                            child.work_ports = Some(HeldPorts {
                                handle,
                                ports: Ports::new(scope, plan),
                            });
                            let value = execute(&mut child, closure, ports)?;
                            child.validate_value(value, call.callback_result)?;
                            // Ports not closed by the worker settle as at scope exit.
                            child.work_ports = None;
                            let snapshot = child.leaving_snapshot(
                                &[(value, call.callback_result)],
                                result_budget,
                            )?;
                            returned_bytes
                                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                                    n.checked_add(snapshot.charge)
                                        .filter(|n| *n <= result_budget)
                                })
                                .map_err(|used| {
                                    RuntimeError::budget(
                                        "worker result bytes",
                                        result_budget as u64,
                                        used.checked_add(snapshot.charge).map(|n| n as u64),
                                    )
                                })?;
                            Ok((snapshot, value))
                        })(
                        );
                        child.work_ports = None;
                        scope.release_permit();
                        let outcome = match result {
                            Ok((snapshot, value)) => {
                                scope.record(index, EventKind::Settled);
                                Ended::Settled(snapshot, value)
                            }
                            Err(error) => {
                                let cancelled =
                                    matches!(error.underlying(), RuntimeError::TaskCancelled);
                                if cancelled {
                                    scope.record(index, EventKind::CancellationAcknowledged);
                                } else {
                                    let mut stop = stop.lock().unwrap_or_else(|e| e.into_inner());
                                    if *stop == ScopeStop::Completed {
                                        *stop = ScopeStop::HostInterruption("worker-interrupted");
                                    }
                                    drop(stop);
                                    request_cancellation(scope, ended);
                                }
                                scope.record(index, EventKind::Interrupted);
                                Ended::Interrupted(tasks::task_error_code(&error))
                            }
                        };
                        *ended[index].lock().unwrap_or_else(|e| e.into_inner()) = outcome;
                        *finished.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
                        finished.1.notify_all();
                    });
                if spawned.is_err() {
                    let mut stop = stop.lock().unwrap_or_else(|e| e.into_inner());
                    if *stop == ScopeStop::Completed {
                        *stop = ScopeStop::HostInterruption("worker-unavailable");
                    }
                    drop(stop);
                    request_cancellation(scope, ended);
                    *finished.0.lock().unwrap_or_else(|e| e.into_inner()) += count - index;
                    finished.1.notify_all();
                    break;
                }
            }
        });
        drop(residents);
        let (progress, events, omitted) = scope.settle();
        let mut stop = *stop.lock().unwrap_or_else(|e| e.into_inner());
        if stop == ScopeStop::Completed && scope.cancellation().is_cancelled() {
            stop = ScopeStop::Cancelled;
        }
        let ended = ended
            .into_iter()
            .map(|e| e.into_inner().unwrap_or_else(|e| e.into_inner()))
            .collect::<Vec<_>>();
        let report = self.work_report(call, &ended, &progress, &events, omitted)?;
        match stop {
            ScopeStop::Completed => self.tagged(call.output, 0, report),
            ScopeStop::Cancelled => {
                let reason = self.work_stop(call, "Cancelled", 0)?;
                self.work_failure(call, reason, Some(report))
            }
            ScopeStop::DeadlineExceeded => {
                let reason = self.work_stop(call, "DeadlineExceeded", 0)?;
                self.work_failure(call, reason, Some(report))
            }
            ScopeStop::HostInterruption(code) => {
                let failure_kind = self.payload_kind(call.output, 1)?;
                let stop_kind = self.field_kind(failure_kind, 0)?;
                let diagnostic_kind = self.payload_kind(stop_kind, 5)?;
                let diagnostic = self.safe_diagnostic(diagnostic_kind, code)?;
                let reason = self.work_stop(call, "HostInterruption", diagnostic)?;
                self.work_failure(call, reason, Some(report))
            }
        }
    }

    fn work_report(
        &mut self,
        call: WorkersCall,
        ended: &[Ended],
        progress: &[host_work::ChannelProgress],
        events: &[host_work::Event],
        omitted: u64,
    ) -> Result<u64, RuntimeError> {
        let report_kind = self.payload_kind(call.output, 0)?;
        let workers_kind = self.field_kind(report_kind, 0)?;
        let state_kind = self.list_shape(workers_kind)?.1;
        let mut states = Vec::with_capacity(ended.len());
        for end in ended {
            states.push(match end {
                Ended::Unstarted => self.new_variant(state_kind, 0, 0, NO_PAYLOAD)?,
                Ended::Settled(snapshot, value) => {
                    let outcome = self.import_snapshot(snapshot, *value, call.callback_result)?;
                    self.tagged(state_kind, 1, outcome)?
                }
                Ended::Interrupted(code) => {
                    let diagnostic =
                        self.safe_diagnostic(self.payload_kind(state_kind, 2)?, code)?;
                    self.tagged(state_kind, 2, diagnostic)?
                }
            });
        }
        let workers = self.build_list(workers_kind, &states)?;
        let channels_kind = self.field_kind(report_kind, 1)?;
        let progress_kind = self.list_shape(channels_kind)?.1;
        let mut channels = Vec::with_capacity(progress.len());
        for channel in progress {
            let name = self.allocate_string(channel.name.clone())?;
            let count = |runtime: &mut Runtime, slot: usize, n: u64| -> Result<u64, RuntimeError> {
                runtime.natural(
                    runtime.field_kind(progress_kind, slot)?,
                    usize::try_from(n).unwrap_or(usize::MAX),
                )
            };
            let accepted = count(self, 1, channel.accepted)?;
            let delivered = count(self, 2, channel.delivered)?;
            let discarded = count(self, 3, channel.discarded)?;
            channels
                .push(self.build_record(progress_kind, &[name, accepted, delivered, discarded])?);
        }
        let channels = self.build_list(channels_kind, &channels)?;
        let events_kind = self.field_kind(report_kind, 2)?;
        let event_kind = self.list_shape(events_kind)?.1;
        let mut recent = Vec::with_capacity(events.len());
        for event in events {
            let sequence = self.natural(
                self.field_kind(event_kind, 0)?,
                usize::try_from(event.sequence).unwrap_or(usize::MAX),
            )?;
            let index_kind = self.field_kind(event_kind, 1)?;
            let index = self.natural(self.field_kind(index_kind, 0)?, event.worker)?;
            let index = self.build_record(index_kind, &[index])?;
            let kind_kind = self.field_kind(event_kind, 2)?;
            let case = match event.kind {
                EventKind::Admitted => 0,
                EventKind::Settled => 1,
                EventKind::CancellationRequested => 2,
                EventKind::CancellationAcknowledged => 3,
                EventKind::Interrupted => 4,
            };
            let kind = self.new_variant(kind_kind, case, 0, NO_PAYLOAD)?;
            recent.push(self.build_record(event_kind, &[sequence, index, kind])?);
        }
        let recent = self.build_list(events_kind, &recent)?;
        let omitted = self.natural(
            self.field_kind(report_kind, 3)?,
            usize::try_from(omitted).unwrap_or(usize::MAX),
        )?;
        self.build_record(report_kind, &[workers, channels, recent, omitted])
    }
}
