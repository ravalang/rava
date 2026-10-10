//! Retained configured native supervision and original diagnostic receipts.
use super::{NativePrepared, ReferencePrepared, evidence::ExampleEvidence, terminal};
use rava_diagnostics::{
    test_sources::{SourceMap, SourceSelection},
    wire::{AdmittedWireError, WireError},
};
use rava_host::{
    source_files::{test_artifact, test_capsule as publication},
    test_capsule::{self as capsule, Capsule2},
    test_process::{
        self as process, ControlIdentity, FrameKind, ProcessReport, WorkerError, WorkerReport,
        WorkerValidationError,
        launch::{LaunchContext, LaunchError},
    },
};
use rava_source::{
    configuration::{ConfigurationLimit, MAX_CONFIGURATION_BYTES},
    diagnostic::Reason,
};
use std::{
    ffi::OsStr, fs::File, mem::size_of, path::Path, sync::atomic::AtomicBool, time::Duration,
};
use terminal::{AdmittedTerminal, TerminalAssertion};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReceiptStatus {
    Passed,
    Failed,
    Faulted,
    Interrupted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReceiptSettlement {
    Completed,
    Failed,
    Unknown,
}
pub(crate) enum ParentError {
    Invalid(&'static str),
    Limit(ConfigurationLimit),
    Wire(WireError),
    Capsule(capsule::Error),
    Publication(publication::Error),
    Launch(LaunchError),
    Artifact(test_artifact::Error),
    Worker(WorkerError),
}

impl std::fmt::Debug for ParentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(value) => f.debug_tuple("Invalid").field(value).finish(),
            Self::Limit(value) => f.debug_tuple("Limit").field(value).finish(),
            Self::Wire(value) => f.debug_tuple("Wire").field(value).finish(),
            Self::Capsule(value) => f.debug_tuple("Capsule").field(value).finish(),
            Self::Publication(value) => f.debug_tuple("Publication").field(value).finish(),
            Self::Launch(value) => f.debug_tuple("Launch").field(value).finish(),
            Self::Artifact(value) => f.debug_tuple("Artifact").field(value).finish(),
            Self::Worker(value) => f.debug_tuple("Worker").field(value).finish(),
        }
    }
}

pub(crate) struct NativeReport<'a> {
    capsule: &'a Capsule2,
    sources: &'a SourceMap,
    worker: WorkerReport,
    terminal: Option<AdmittedTerminal>,
    terminal_failure: Option<AdmittedWireError>,
    worker_baseline: usize,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
impl std::fmt::Debug for NativeReport<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeReport")
            .field("status", &self.status())
            .field("settlement", &self.settlement())
            .field("metadata_bytes", &self.metadata_bytes)
            .field("peak_metadata_bytes", &self.peak_metadata_bytes)
            .finish_non_exhaustive()
    }
}
impl NativeReport<'_> {
    pub(crate) fn capsule(&self) -> &Capsule2 {
        self.capsule
    }
    pub(crate) fn sources(&self) -> &SourceMap {
        self.sources
    }
    pub(crate) fn worker(&self) -> &WorkerReport {
        &self.worker
    }
    pub(crate) fn terminal(&self) -> Option<&AdmittedTerminal> {
        self.terminal.as_ref()
    }
    pub(crate) fn terminal_failure(&self) -> Option<&AdmittedWireError> {
        self.terminal_failure.as_ref()
    }
    pub(crate) fn status(&self) -> ReceiptStatus {
        classify(
            self.worker.process(),
            self.terminal.as_ref(),
            self.terminal_failure.is_some(),
            self.worker.metadata_limit().is_some(),
        )
    }
    pub(crate) fn settlement(&self) -> ReceiptSettlement {
        let process = self.worker.process();
        let result = settled(&process.settlement);
        if self.status() == ReceiptStatus::Faulted && result == ReceiptSettlement::Completed {
            ReceiptSettlement::Failed
        } else {
            result
        }
    }
    pub(crate) fn metadata_limit(&self) -> Option<ConfigurationLimit> {
        if let Some(AdmittedWireError::Limit(limit)) = self.terminal_failure {
            return Some(limit);
        }
        self.worker
            .metadata_limit()
            .map(|limit| rebase_limit(*limit, self.worker_baseline, MAX_CONFIGURATION_BYTES))
    }
    /// Add the caller's retained receipt to this report's owned descendants.
    #[cfg(test)]
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    /// Includes preparation/supervision workspace beside the report's owners.
    #[cfg(test)]
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}

fn classify(
    process: &ProcessReport,
    terminal: Option<&AdmittedTerminal>,
    semantic_failure: bool,
    metadata_failure: bool,
) -> ReceiptStatus {
    if matches!(
        process.fault,
        Some(process::Fault::Timeout | process::Fault::Cancelled)
    ) {
        return ReceiptStatus::Interrupted;
    }
    if semantic_failure
        || metadata_failure
        || process.fault.is_some()
        || process.preparation_failure.is_some()
        || !process.settlement.leader_reaped
        || !process.settlement.group_absent
    {
        return ReceiptStatus::Faulted;
    }
    let Some(terminal) = terminal else {
        return ReceiptStatus::Faulted;
    };
    match terminal.assertion() {
        Some(TerminalAssertion::Passed) if terminal.diagnostics().is_empty() => {
            ReceiptStatus::Passed
        }
        Some(TerminalAssertion::Failed)
            if terminal.diagnostics().iter().all(|item| {
                item.diagnostic()
                    .explanation
                    .as_ref()
                    .is_some_and(|explanation| {
                        matches!(
                            explanation.reason,
                            Reason::TestAssertionFalse
                                | Reason::TestRuleViolation
                                | Reason::TestConcerns
                        )
                    })
            }) =>
        {
            ReceiptStatus::Failed
        }
        _ => ReceiptStatus::Faulted,
    }
}
fn settled(settlement: &process::Settlement) -> ReceiptSettlement {
    if settlement.kill_requested || !settlement.leader_reaped || !settlement.group_absent {
        ReceiptSettlement::Unknown
    } else if settlement.term_requested {
        ReceiptSettlement::Failed
    } else {
        ReceiptSettlement::Completed
    }
}

struct Budget {
    used: usize,
    peak: usize,
}
impl Budget {
    fn new(caller: usize) -> Result<Self, ParentError> {
        let mut value = Self { used: 0, peak: 0 };
        value.reserve(caller)?;
        Ok(value)
    }
    fn reserve(&mut self, bytes: usize) -> Result<(), ParentError> {
        let observed = self.used.saturating_add(bytes);
        if observed > MAX_CONFIGURATION_BYTES {
            return Err(ParentError::Limit(ConfigurationLimit {
                resource: "native test parent metadata bytes",
                maximum: MAX_CONFIGURATION_BYTES,
                observed,
            }));
        }
        self.used = observed;
        self.peak = self.peak.max(observed);
        Ok(())
    }
    fn remaining(&self) -> usize {
        MAX_CONFIGURATION_BYTES - self.used
    }
    fn release(&mut self, bytes: usize) {
        self.used = self.used.checked_sub(bytes).expect("retained parent owner");
    }
    fn retain(&mut self, bytes: usize, peak: usize) -> Result<(), ParentError> {
        self.reserve(peak)?;
        self.release(peak.checked_sub(bytes).expect("retained owner below peak"));
        Ok(())
    }
    fn failed_child(&mut self) {
        // A failing child exposes its attempted limit, rather than its released
        // temporary receipt. Its granted window bounds the actual live peak.
        self.peak = MAX_CONFIGURATION_BYTES;
    }
    fn copy_digest(&mut self, digest: &str) -> Result<String, ParentError> {
        if !rava_source::identity::valid_digest(digest) {
            return Err(ParentError::Invalid("native parent control digest"));
        }
        self.reserve(digest.len())?;
        let mut value = String::new();
        value
            .try_reserve_exact(digest.len())
            .map_err(|_| ParentError::Wire(WireError::Allocation))?;
        self.reserve(value.capacity().saturating_sub(digest.len()))?;
        value.push_str(digest);
        Ok(value)
    }
}
// Owned child headers are admitted by their constructors beside this workspace.
// The parent frame holds only borrowed views, ledger/scalar state and errors.
const WORKSPACE: usize = size_of::<Budget>()
    + size_of::<Option<ExampleEvidence<'static>>>()
    + 3 * size_of::<Option<AdmittedWireError>>()
    + size_of::<ParentError>()
    + 4 * size_of::<std::slice::Iter<'static, capsule::SourceInput2>>()
    + 4 * size_of::<std::slice::Iter<'static, SourceSelection<'static>>>()
    + 48 * size_of::<usize>()
    + size_of::<Target>();

fn rebase_limit(limit: ConfigurationLimit, baseline: usize, maximum: usize) -> ConfigurationLimit {
    ConfigurationLimit {
        resource: limit.resource,
        maximum,
        observed: baseline.saturating_add(limit.observed),
    }
}
fn rebase_wire(error: AdmittedWireError, baseline: usize) -> AdmittedWireError {
    match error {
        AdmittedWireError::Limit(limit) => {
            AdmittedWireError::Limit(rebase_limit(limit, baseline, MAX_CONFIGURATION_BYTES))
        }
        other => other,
    }
}
fn publication_error(error: publication::Error, baseline: usize) -> ParentError {
    match error.failure {
        publication::Failure::Limit {
            maximum: _,
            observed,
        } => ParentError::Limit(ConfigurationLimit {
            resource: "test capsule publication metadata bytes",
            maximum: MAX_CONFIGURATION_BYTES,
            observed: baseline.saturating_add(observed),
        }),
        _ => ParentError::Publication(error),
    }
}
fn launch_error(error: LaunchError, baseline: usize) -> ParentError {
    match error {
        LaunchError::Limit(limit) => {
            ParentError::Limit(rebase_limit(limit, baseline, MAX_CONFIGURATION_BYTES))
        }
        other => ParentError::Launch(other),
    }
}
fn worker_error(error: WorkerError, baseline: usize) -> ParentError {
    match error {
        WorkerError::Limit(limit) => {
            ParentError::Limit(rebase_limit(limit, baseline, MAX_CONFIGURATION_BYTES))
        }
        other => ParentError::Worker(other),
    }
}

enum Target<'a> {
    Native(&'a NativePrepared),
    Reference {
        prepared: &'a ReferencePrepared,
        directory: &'a File,
        executable: &'a Path,
        arguments: &'a [&'a OsStr],
    },
}
impl<'a> Target<'a> {
    fn capsule(&self) -> &'a Capsule2 {
        match self {
            Self::Native(value) => value.capsule(),
            Self::Reference { prepared, .. } => prepared.capsule(),
        }
    }
    fn capsule_metadata_bytes(&self) -> usize {
        match self {
            Self::Native(value) => value.capsule_metadata_bytes(),
            Self::Reference { prepared, .. } => prepared.capsule_metadata_bytes(),
        }
    }
    fn additional_metadata_bytes(&self) -> usize {
        match self {
            Self::Native(value) => value.additional_metadata_bytes(),
            Self::Reference { prepared, .. } => prepared.additional_metadata_bytes(),
        }
    }
    fn directory(&self) -> &'a File {
        match self {
            Self::Native(value) => value.capsule_directory(),
            Self::Reference { directory, .. } => directory,
        }
    }
    fn evidence(&self) -> Result<Option<ExampleEvidence<'a>>, WireError> {
        match self {
            Self::Native(value) => value.terminal_evidence(),
            Self::Reference { prepared, .. } => prepared.terminal_evidence(),
        }
    }
}
fn join_originals(
    capsule: &Capsule2,
    sources: &SourceMap,
    selection: &[SourceSelection<'_>],
) -> Result<(), ParentError> {
    let binding = &capsule.binding;
    if sources.snapshot() != binding.snapshot
        || sources.resolved_original_count() != Some(binding.sources.rows().len())
        || selection.len() > binding.sources.rows().len()
    {
        return Err(ParentError::Invalid("native parent source inventory"));
    }
    for row in binding.sources.rows() {
        let original = sources
            .resolved_original(row.original.file, row.original.revision)
            .ok_or(ParentError::Invalid("native parent original source"))?;
        if original.key != row.key
            || original.digest != row.digest
            || original.snapshot.name() != row.name
            || original.snapshot.text() != row.text
        {
            return Err(ParentError::Invalid(
                "native parent original source identity",
            ));
        }
    }
    for (index, selected) in selection.iter().enumerate() {
        if selection[..index]
            .iter()
            .any(|prior| prior.key == selected.key)
            || !binding.sources.rows().iter().any(|row| {
                row.key == selected.key
                    && sources
                        .resolved_original(row.original.file, row.original.revision)
                        .is_some_and(|original| {
                            (original.snapshot.file(), original.snapshot.revision())
                                == selected.physical
                        })
            })
        {
            return Err(ParentError::Invalid(
                "native parent selected physical original",
            ));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn read_and_project(
    capsule: &Capsule2,
    sources: &SourceMap,
    evidence: Option<&ExampleEvidence<'_>>,
    selection: &[SourceSelection<'_>],
    kind: FrameKind,
    bytes: &[u8],
    remaining: usize,
    peak: &mut usize,
) -> Result<AdmittedTerminal, AdmittedWireError> {
    let terminal = terminal::restore_terminal(
        capsule, sources, evidence, selection, kind, bytes, remaining,
    )?;
    *peak = (*peak).max(terminal.peak_metadata_bytes());
    let terminal = if let Some(evidence) = evidence {
        terminal.project_example(capsule, sources, evidence, remaining)?
    } else {
        terminal
    };
    *peak = (*peak).max(terminal.peak_metadata_bytes());
    Ok(terminal)
}

/// Caller retains SourceMap, prepared/launch owners and selection backing.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_native<'a>(
    prepared: &'a NativePrepared,
    sources: &'a SourceMap,
    launch: &LaunchContext,
    selection: &[SourceSelection<'_>],
    caller_metadata: usize,
    timeout: Duration,
    cancellation: &AtomicBool,
) -> Result<NativeReport<'a>, ParentError> {
    run(
        Target::Native(prepared),
        sources,
        launch,
        selection,
        caller_metadata,
        timeout,
        cancellation,
    )
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_reference<'a>(
    prepared: &'a ReferencePrepared,
    directory: &'a File,
    executable: &'a Path,
    arguments: &'a [&'a OsStr],
    sources: &'a SourceMap,
    launch: &LaunchContext,
    caller_metadata: usize,
    timeout: Duration,
    cancellation: &AtomicBool,
) -> Result<NativeReport<'a>, ParentError> {
    run(
        Target::Reference {
            prepared,
            directory,
            executable,
            arguments,
        },
        sources,
        launch,
        &[],
        caller_metadata,
        timeout,
        cancellation,
    )
}
#[allow(clippy::too_many_arguments)]
fn run<'a>(
    target: Target<'a>,
    sources: &'a SourceMap,
    launch: &LaunchContext,
    selection: &[SourceSelection<'_>],
    caller_metadata: usize,
    timeout: Duration,
    cancellation: &AtomicBool,
) -> Result<NativeReport<'a>, ParentError> {
    let known = sources
        .resolved_metadata_bytes()
        .ok_or(ParentError::Invalid(
            "native parent needs an admitted source map",
        ))?
        .saturating_add(target.additional_metadata_bytes())
        .saturating_add(launch.metadata_bytes())
        .saturating_add(selection.len().saturating_mul(size_of::<SourceSelection>()));
    if caller_metadata < known {
        return Err(ParentError::Invalid(
            "native parent caller receipt omits retained owners",
        ));
    }
    let mut budget = Budget::new(caller_metadata)?;
    budget.reserve(size_of::<NativeReport>() + WORKSPACE)?;
    let capsule = target.capsule();
    let expected_engine = match target {
        Target::Native(_) => capsule::Engine::Native,
        Target::Reference { .. } => capsule::Engine::Reference,
    };
    if capsule.binding.engine != expected_engine {
        return Err(ParentError::Invalid("configured parent engine"));
    }
    join_originals(capsule, sources, selection)?;
    let (worker, terminal, terminal_failure, worker_baseline) = {
        let evidence = target.evidence().map_err(ParentError::Wire)?;

        budget.reserve(size_of::<Vec<u8>>())?;
        let external = budget
            .used
            .checked_sub(target.capsule_metadata_bytes())
            .ok_or(ParentError::Invalid("native parent capsule-owner receipt"))?;
        let admission = capsule.validate(external).map_err(ParentError::Capsule)?;
        budget.peak = budget.peak.max(admission.peak_metadata_bytes);
        let bytes = capsule.encode(external).map_err(ParentError::Capsule)?;
        let baseline = budget.used;
        let published = publication::ReadOnlyCapsule::publish(
            target.directory(),
            OsStr::new("worker-capsule-2"),
            &bytes,
            cancellation,
            budget.remaining(),
        )
        .map_err(|error| publication_error(error, baseline))?;
        budget.retain(published.metadata_bytes(), published.peak_metadata_bytes())?;
        drop(bytes);
        budget.release(size_of::<Vec<u8>>());

        budget.reserve(size_of::<ControlIdentity>())?;
        let identity = ControlIdentity {
            prepared_digest: budget.copy_digest(&capsule.prepared_digest)?,
            export_digest: budget.copy_digest(&capsule.binding.export_digest)?,
        };
        let identity_bytes = size_of::<ControlIdentity>()
            + identity.prepared_digest.capacity()
            + identity.export_digest.capacity();
        let baseline = budget.used;
        let command = match &target {
            Target::Native(prepared) => launch.command(prepared.path(), &[], budget.remaining()),
            Target::Reference {
                executable,
                arguments,
                ..
            } => launch.command(executable, arguments, budget.remaining()),
        }
        .map_err(|error| launch_error(error, baseline))?;
        let command_bytes = command.metadata_bytes();
        budget.reserve(command_bytes)?;
        if let Target::Native(prepared) = &target {
            prepared
                .revalidate_for_launch(cancellation)
                .map_err(ParentError::Artifact)?;
        }

        let worker_baseline = budget.used;
        let worker_allowance = budget.remaining();
        let mut semantic_peak = 0;
        let mut terminal_failure = None;
        let worker = command
            .run(
                published.file(),
                &identity,
                timeout,
                cancellation,
                worker_allowance,
                |kind, bytes, remaining| {
                    let live_worker = worker_allowance
                        .checked_sub(remaining)
                        .expect("supervisor grants its actual remaining allowance");
                    let mut child_peak = 0;
                    let result = read_and_project(
                        capsule,
                        sources,
                        evidence.as_ref(),
                        selection,
                        kind,
                        bytes,
                        remaining,
                        &mut child_peak,
                    );
                    semantic_peak = semantic_peak.max(live_worker.saturating_add(child_peak));
                    match result {
                        Ok(terminal) => {
                            drop(terminal);
                            Ok(())
                        }
                        Err(error) => {
                            semantic_peak = semantic_peak.max(worker_allowance);
                            terminal_failure = Some(rebase_wire(
                                error,
                                worker_baseline.saturating_add(live_worker),
                            ));
                            Err(match error {
                                AdmittedWireError::Limit(limit) => WorkerValidationError::Limit(
                                    rebase_limit(limit, live_worker, worker_allowance),
                                ),
                                AdmittedWireError::Wire(_) => WorkerValidationError::Invalid(
                                    "invalid resolved test terminal evidence",
                                ),
                            })
                        }
                    }
                },
            )
            .map_err(|error| worker_error(error, worker_baseline))?;
        budget.retain(worker.metadata_bytes(), worker.peak_metadata_bytes())?;
        budget.peak = budget
            .peak
            .max(worker_baseline.saturating_add(semantic_peak));
        budget.release(command_bytes);
        let published_bytes = published.metadata_bytes();
        drop(published);
        budget.release(published_bytes);
        drop(identity);
        budget.release(identity_bytes);

        let raw = worker.process();
        let frame = raw
            .result
            .as_ref()
            .map(|bytes| (FrameKind::Result, bytes.as_slice()))
            .or_else(|| {
                raw.preparation_failure
                    .as_ref()
                    .map(|bytes| (FrameKind::PreparationFailure, bytes.as_slice()))
            });
        let terminal = if let Some((kind, bytes)) = frame {
            let baseline = budget.used;
            let mut peak = 0;
            match read_and_project(
                capsule,
                sources,
                evidence.as_ref(),
                selection,
                kind,
                bytes,
                budget.remaining(),
                &mut peak,
            ) {
                Ok(terminal) => {
                    budget.retain(terminal.metadata_bytes(), peak)?;
                    Some(terminal)
                }
                Err(error) => {
                    budget.failed_child();
                    terminal_failure = Some(rebase_wire(error, baseline));
                    None
                }
            }
        } else {
            None
        };
        (worker, terminal, terminal_failure, worker_baseline)
    };
    budget.release(WORKSPACE);
    budget.release(size_of::<WorkerReport>());
    if terminal.is_some() {
        budget.release(size_of::<AdmittedTerminal>());
    }
    Ok(NativeReport {
        capsule,
        sources,
        worker,
        terminal,
        terminal_failure,
        worker_baseline,
        metadata_bytes: budget.used - caller_metadata,
        peak_metadata_bytes: budget.peak - caller_metadata,
    })
}

#[cfg(test)]
mod tests;
