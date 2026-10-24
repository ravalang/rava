//! Native and reference tasks use one isolated-runtime batch and result publisher.
use super::*;
use num_traits::ToPrimitive;
use rava_host::tasks::{self as scheduler, Batch, Completion, Policy, Stop, TaskContext};
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Clone, Copy, Debug)]
pub struct TaskCall {
    pub arguments: [(u64, u32); 3],
    pub output: u32,
    pub callback_result: u32,
    pub until_imperfect: bool,
}
struct Returned {
    snapshot: task_transfer::Snapshot,
    value: u64,
}
impl Runtime {
    pub fn with_task_limits(mut self, limits: TaskLimits) -> Self {
        self.task_limits = limits;
        self
    }
    /// Install the owned execution token before entering the root frame.
    pub fn set_execution_cancellation(
        &mut self,
        cancellation: rava_host::transport::Cancellation,
    ) -> Result<(), RuntimeError> {
        if self.execution_cancellation.is_some() || !self.frames.is_empty() {
            return Err(RuntimeError::InvalidKind);
        }
        self.execution_cancellation = Some(cancellation);
        Ok(())
    }
    pub fn task_id(&self) -> u64 {
        self.task_context.as_ref().map_or(1, TaskContext::id)
    }
    pub fn task_checkpoint(&self) -> Result<(), RuntimeError> {
        let execution_expired = self.task_context.is_none()
            && self
                .execution_cancellation
                .as_ref()
                .is_some_and(|token| token.is_cancelled())
            && self.execution_cleanup.fetch_add(1, Ordering::AcqRel)
                >= self.task_limits.cleanup_steps;
        if execution_expired || self.task_context.as_ref().is_some_and(|c| !c.checkpoint()) {
            Err(RuntimeError::TaskCancelled)
        } else {
            Ok(())
        }
    }
    pub(super) fn task_cancellation(&self) -> rava_host::transport::Cancellation {
        match (&self.task_context, &self.execution_cancellation) {
            (Some(context), _) => context.cancellation(),
            (None, Some(token)) => token.clone(),
            (None, None) => Default::default(),
        }
    }
    pub(super) fn task_external_started(&self) {
        if let Some(context) = &self.task_context {
            context.external_started();
        }
    }
    pub fn run_task_batch<F>(&mut self, call: TaskCall, execute: F) -> Result<u64, RuntimeError>
    where
        F: Fn(&mut Runtime, u64) -> Result<u64, RuntimeError> + Sync,
    {
        self.collection_transaction(|parent| parent.tasks_inner(call, &execute))
    }
    fn tasks_inner<F>(&mut self, call: TaskCall, execute: &F) -> Result<u64, RuntimeError>
    where
        F: Fn(&mut Runtime, u64) -> Result<u64, RuntimeError> + Sync,
    {
        let [(jobs, jk), (maximum, mk), (authority, ak)] = call.arguments;
        let callback = self.list_shape(jk)?.1;
        rava_core::resources::validate_task_signature(
            self,
            &[jk, mk, ak],
            call.output,
            callback,
            call.callback_result,
            call.until_imperfect,
        )
        .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
        // The caller holds the eight 0.1 effects; a 0.2 caller may hold more.
        if self.effect_frames.last().copied().unwrap_or(0) & 0xff != 0xff {
            // The task operations require exactly the eight 0.1 effects.
            return Err(RuntimeError::Host(rava_host::HostError::effects(
                "run tasks",
                rava_core::LanguageProfile::V0_1
                    .effect_names()
                    .iter()
                    .map(|s| (*s).into())
                    .collect(),
                effect_names(self.effect_frames.last().copied().unwrap_or(0)),
            )));
        }
        let maximum = self.ri(maximum, mk)?.to_usize();
        if maximum == Some(0) && !call.until_imperfect {
            return self.failed(call.output, "InvalidLimit");
        }
        let values = self.list_values(jobs, jk)?;
        let count = values.len();
        macro_rules! denial {
            ($stop:expr) => {
                self.task_result(
                    call,
                    Batch::<Returned> {
                        total: count,
                        stop: $stop,
                        results: vec![],
                        events: vec![],
                    },
                )
            };
        }
        if maximum == Some(0) {
            return denial!(Stop::InvalidLimit);
        }
        let Some(maximum) = maximum else {
            return denial!(Stop::AdmissionDenied);
        };
        let grant = match self.grant_value(authority, ak, rava_host::Kind::TaskAuthority) {
            Ok(g) => g,
            Err(_) => return denial!(Stop::AdmissionDenied),
        };
        let authority = match self.host.task_authority(grant) {
            Ok(a) => a,
            Err(_) => return denial!(Stop::AdmissionDenied),
        };
        let limits = self.task_limits;
        let publication = count
            .checked_mul(8192)
            .and_then(|n| n.checked_add(4096))
            .ok_or(RuntimeError::budget(
                "task report bytes",
                self.heap_budget as u64,
                None,
            ))?;
        let remaining = self
            .heap_budget
            .saturating_sub(self.charged_bytes)
            .saturating_sub(self.collection_temporary);
        if count > limits.jobs || maximum > authority.maximum() || publication > remaining {
            return denial!(Stop::AdmissionDenied);
        }
        let snapshot = match self.snapshot(
            &[(jobs, jk)],
            limits.transfer_bytes.min(remaining - publication),
        ) {
            Ok(snapshot) => snapshot,
            Err(RuntimeError::Host(_) | RuntimeError::Limit(_)) => {
                return denial!(Stop::AdmissionDenied);
            }
            Err(error) => return Err(error),
        };
        let schemas = self.task_schemas();
        let host = Mutex::new(self.host.fork_task().map_err(RuntimeError::Host)?);
        let grants = self.grants.clone();
        let runtime_limits = self.limits;
        let heap = self.heap_budget;
        let budgets = self.budgets;
        let audio = self.audio_limits;
        let images = self.image_limits;
        let services = self.service_limits;
        let returned_bytes = AtomicUsize::new(0);
        let result_budget = limits.transfer_bytes.min(remaining - publication);
        let parent_context = self.task_context.clone();
        let execution_cancellation = self.execution_cancellation.clone();
        let batch = scheduler::run_with_cancellation(
            authority,
            count,
            maximum,
            if call.until_imperfect {
                Policy::UntilImperfect
            } else {
                Policy::CollectAll
            },
            limits,
            parent_context.as_ref(),
            execution_cancellation.as_ref(),
            |index, context| {
                let mut child = Runtime::with_heap_budget(runtime_limits, heap)
                    .with_budgets(budgets)
                    .with_task_limits(limits);
                child.audio_limits = audio;
                child.image_limits = images;
                child.service_limits = services;
                child.task_context = Some(context.clone());
                child.execution_cancellation = execution_cancellation.clone();
                child.install_task_schemas(&schemas);
                let result = (|| {
                    child.install_host(
                        host.lock()
                            .map_err(|_| {
                                RuntimeError::Host(rava_host::HostError::internal(
                                    "start task",
                                    "The shared task host lock was poisoned.",
                                ))
                            })?
                            .fork_task()
                            .map_err(RuntimeError::Host)?,
                        grants.clone(),
                    )?;
                    child.enter()?;
                    let closure = child.import_snapshot(&snapshot, values[index], callback)?;
                    let value = execute(&mut child, closure)?;
                    child.validate_value(value, call.callback_result)?;
                    if !child.open_streams.is_empty() || child.leaked_stream {
                        return Err(RuntimeError::Host(rava_host::HostError::resource(
                            "finish task",
                            "Stream",
                            "an unclosed stream remains",
                            "Close each stream before returning from the task.",
                        )));
                    }
                    let imperfect = child.variant(value, call.callback_result)?.case == 1;
                    let snapshot =
                        child.leaving_snapshot(&[(value, call.callback_result)], result_budget)?;
                    returned_bytes
                        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                            n.checked_add(snapshot.charge)
                                .filter(|n| *n <= result_budget)
                        })
                        .map_err(|used| {
                            RuntimeError::budget(
                                "task result bytes",
                                result_budget as u64,
                                used.checked_add(snapshot.charge).map(|n| n as u64),
                            )
                        })?;
                    Ok(Completion::Settled {
                        value: Returned { snapshot, value },
                        imperfect,
                    })
                })();
                match result {
                    Ok(value) => value,
                    Err(e) => Completion::Interrupted {
                        diagnostic: task_error_code(&e),
                        external: context.may_have_external_effects(),
                        cancelled: matches!(e.underlying(), RuntimeError::TaskCancelled),
                    },
                }
            },
        );
        self.task_result(call, batch)
    }
    fn task_index(&mut self, kind: u32, index: usize) -> Result<u64, RuntimeError> {
        let value = self.natural(self.field_kind(kind, 0)?, index)?;
        self.build_record(kind, &[value])
    }
    fn task_diagnostic(&mut self, kind: u32, code: &str) -> Result<u64, RuntimeError> {
        let value = self.allocate_string(code.into())?;
        self.build_record(kind, &[value])
    }
    fn task_named(&mut self, kind: u32, name: &str, payload: u64) -> Result<u64, RuntimeError> {
        let case = self
            .variant_schema(kind)?
            .cases
            .iter()
            .position(|c| c.name == name)
            .ok_or(RuntimeError::InvalidKind)?;
        self.tagged(kind, case, payload)
    }
    fn task_progress(
        &mut self,
        kind: u32,
        call: TaskCall,
        batch: &Batch<Returned>,
    ) -> Result<u64, RuntimeError> {
        let total = self.natural(self.field_kind(kind, 0)?, batch.total)?;
        let settled_kind = self.field_kind(kind, 1)?;
        let indexed_kind = self.list_shape(settled_kind)?.1;
        let unstarted_kind = self.field_kind(kind, 2)?;
        let index_kind = self.list_shape(unstarted_kind)?.1;
        let interrupted_kind = self.field_kind(kind, 3)?;
        let interruption_kind = self.list_shape(interrupted_kind)?.1;
        let event_kind = self.field_kind(kind, 4)?;
        let event_item = self.list_shape(event_kind)?.1;
        let mut settled = vec![];
        let mut unstarted = vec![];
        let mut interrupted = vec![];
        for index in 0..batch.total {
            match batch.results.get(index).and_then(Option::as_ref) {
                Some(Completion::Settled { value, .. }) => {
                    let result =
                        self.import_snapshot(&value.snapshot, value.value, call.callback_result)?;
                    let i = self.task_index(self.field_kind(indexed_kind, 0)?, index)?;
                    settled.push(self.build_record(indexed_kind, &[i, result])?);
                }
                Some(Completion::Interrupted {
                    diagnostic,
                    external,
                    cancelled,
                }) => {
                    let i = self.task_index(self.field_kind(interruption_kind, 0)?, index)?;
                    let d =
                        self.task_diagnostic(self.field_kind(interruption_kind, 1)?, diagnostic)?;
                    let c = self.task_named(
                        self.field_kind(interruption_kind, 2)?,
                        if *external { "Unknown" } else { "NotSubmitted" },
                        0,
                    )?;
                    interrupted.push(
                        self.build_record(interruption_kind, &[i, d, c, u64::from(*cancelled)])?,
                    );
                }
                None => unstarted.push(self.task_index(index_kind, index)?),
            }
        }
        let mut events = vec![];
        for event in &batch.events {
            let seq = self.natural(self.field_kind(event_item, 0)?, event.sequence)?;
            let index = self.task_index(self.field_kind(event_item, 1)?, event.index)?;
            let ek = self.task_named(
                self.field_kind(event_item, 2)?,
                match event.kind {
                    scheduler::EventKind::Admitted => "Admitted",
                    scheduler::EventKind::Settled => "Settled",
                    scheduler::EventKind::CancellationRequested => "CancellationRequested",
                    scheduler::EventKind::CancellationAcknowledged => "CancellationAcknowledged",
                    scheduler::EventKind::Interrupted => "Interrupted",
                },
                0,
            )?;
            events.push(self.build_record(event_item, &[seq, index, ek])?);
        }
        let settled = self.build_list(settled_kind, &settled)?;
        let unstarted = self.build_list(unstarted_kind, &unstarted)?;
        let interrupted = self.build_list(interrupted_kind, &interrupted)?;
        let events = self.build_list(event_kind, &events)?;
        self.build_record(kind, &[total, settled, unstarted, interrupted, events])
    }
    fn task_result(&mut self, call: TaskCall, batch: Batch<Returned>) -> Result<u64, RuntimeError> {
        let out = call.output;
        if call.until_imperfect {
            let state_kind = self.field_kind(out, 0)?;
            let (name, payload) = match batch.stop {
                Stop::Completed => ("Completed", 0),
                Stop::Imperfect(i) => (
                    "Imperfect",
                    self.task_index(self.payload_kind(state_kind, 1)?, i)?,
                ),
                Stop::InvalidLimit => ("InvalidLimit", 0),
                Stop::AdmissionDenied => ("AdmissionDenied", 0),
                Stop::Cancelled => ("Cancelled", 0),
                Stop::HostInterruption(code) => (
                    "HostInterruption",
                    self.task_diagnostic(self.payload_kind(state_kind, 5)?, code)?,
                ),
            };
            let state = self.task_named(state_kind, name, payload)?;
            let progress = self.task_progress(self.field_kind(out, 1)?, call, &batch)?;
            return self.build_record(out, &[state, progress]);
        }
        match batch.stop {
            Stop::Completed => {
                let mut values = vec![];
                for result in batch.results {
                    let Some(Completion::Settled { value, .. }) = result else {
                        return Err(RuntimeError::Internal(
                            crate::checks::Check::CompletedBatchLacksSettledOutcome,
                        ));
                    };
                    values.push(self.import_snapshot(
                        &value.snapshot,
                        value.value,
                        call.callback_result,
                    )?);
                }
                let list = self.build_list(self.payload_kind(out, 0)?, &values)?;
                self.tagged(out, 0, list)
            }
            Stop::InvalidLimit => self.failed(out, "InvalidLimit"),
            Stop::AdmissionDenied => self.failed(out, "AdmissionDenied"),
            Stop::Cancelled => {
                let issue = self.payload_kind(out, 1)?;
                let progress = self.task_progress(self.payload_kind(issue, 2)?, call, &batch)?;
                let issue = self.task_named(issue, "Cancelled", progress)?;
                self.tagged(out, 1, issue)
            }
            Stop::HostInterruption(code) => {
                let issue = self.payload_kind(out, 1)?;
                let interrupted = self.payload_kind(issue, 3)?;
                let diagnostic = self.task_diagnostic(self.field_kind(interrupted, 0)?, code)?;
                let progress =
                    self.task_progress(self.field_kind(interrupted, 1)?, call, &batch)?;
                let payload = self.build_record(interrupted, &[diagnostic, progress])?;
                let issue = self.task_named(issue, "HostInterruption", payload)?;
                self.tagged(out, 1, issue)
            }
            Stop::Imperfect(_) => Err(RuntimeError::Internal(
                crate::checks::Check::CollectAllStoppedOnAnImperfectOutcome,
            )),
        }
    }
}
pub(crate) fn task_error_code(error: &RuntimeError) -> &'static str {
    match error.underlying() {
        RuntimeError::TaskCancelled => "task-cancelled",
        RuntimeError::Limit(_) => "task-resource-limit",
        RuntimeError::Host(_) => "task-host",
        RuntimeError::InvalidHandle | RuntimeError::InvalidKind => "task-value",
        _ => "task-runtime",
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        for (_, grant) in std::mem::take(&mut self.cell_grants) {
            self.host.release_cell(grant);
        }
        for (_, stream) in std::mem::take(&mut self.stream_handles) {
            let _ = self.host.close_stream(stream);
        }
        // Readers and writers this runtime still owns are released with it.
        self.io_handles.clear();
        self.host.end_io_task(self.resource_task);
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    #[test]
    fn explicit_execution_token_reaches_services_and_bounded_cleanup() {
        let token = rava_host::transport::Cancellation::default();
        let mut runtime = Runtime::default().with_task_limits(TaskLimits {
            cleanup_steps: 2,
            ..TaskLimits::default()
        });
        assert!(runtime.task_checkpoint().is_ok());
        assert!(!runtime.task_cancellation().is_cancelled());
        runtime.set_execution_cancellation(token.clone()).unwrap();
        assert!(
            runtime
                .set_execution_cancellation(Default::default())
                .is_err()
        );
        let service = runtime.task_cancellation();
        token.cancel();
        assert!(service.is_cancelled());
        assert!(runtime.task_checkpoint().is_ok());
        assert!(runtime.task_checkpoint().is_ok());
        assert!(matches!(
            runtime.task_checkpoint(),
            Err(RuntimeError::TaskCancelled)
        ));
        assert!(matches!(
            runtime.task_checkpoint(),
            Err(RuntimeError::TaskCancelled)
        ));
    }
}
