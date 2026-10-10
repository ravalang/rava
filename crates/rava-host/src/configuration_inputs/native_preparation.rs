//! Selected native execution after physical, platform and driver-plan checks.
use super::{
    LoadError, check_limit,
    native_driver::{CheckedDriverTrace, check_driver_trace},
    native_files::ObservedNativeNamespaces,
    native_host::ObservedNativeHost,
    native_plan::{BoundCommand, BoundNativePlan},
};
use crate::test_process::{self, Fault, ProbeError, Settlement};
use rava_source::configuration::{
    ConfigurationError, ConfigurationErrorKind, DriverStage, MAX_CONFIGURATION_BYTES,
};
use std::{
    fmt, io,
    mem::size_of,
    os::unix::ffi::OsStrExt,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
};

const OUTPUT_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativePhase {
    Probe,
    Execution,
}

#[derive(Debug)]
pub struct NativeProcessFailure {
    pub stage: DriverStage,
    pub phase: NativePhase,
    pub spawned: bool,
    pub cancelled: bool,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub fault: Option<Fault>,
    pub settlement: Settlement,
}
#[derive(Debug)]
pub enum NativePreparationError {
    Input(LoadError),
    Process(NativeProcessFailure),
    /// The supervisor owns cleanup if an I/O setup error occurs after spawn.
    Io {
        stage: DriverStage,
        phase: NativePhase,
        error: io::Error,
    },
    Cancelled,
    State,
}
impl fmt::Display for NativePreparationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(error) => error.fmt(f),
            Self::Process(value) => write!(f, "native {:?} {:?} failed", value.stage, value.phase),
            Self::Io {
                stage,
                phase,
                error,
            } => write!(f, "native {stage:?} {phase:?} I/O failed: {}", error.kind()),
            Self::Cancelled => f.write_str("native build was cancelled"),
            Self::State => f.write_str("native execution requires its preceding successful stage"),
        }
    }
}
impl std::error::Error for NativePreparationError {}
impl From<LoadError> for NativePreparationError {
    fn from(value: LoadError) -> Self {
        Self::Input(value)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ready,
    Compiled,
    Linked,
    Failed,
}

/// A stage permit tied to the original input observations and canonical plan.
#[derive(Debug)]
pub struct PreparedNative<'a, 'inputs: 'a> {
    plan: &'a BoundNativePlan<'a>,
    observations: &'a mut ObservedNativeNamespaces<'inputs>,
    cancellation: &'a AtomicBool,
    host: ObservedNativeHost<'a>,
    compile_trace: Option<CheckedDriverTrace<'a>>,
    link_trace: Option<CheckedDriverTrace<'a>>,
    maximum: usize,
    state: State,
}
impl<'a, 'inputs: 'a> PreparedNative<'a, 'inputs> {
    pub fn prepare(
        plan: &'a BoundNativePlan<'a>,
        observations: &'a mut ObservedNativeNamespaces<'inputs>,
        cancellation: &'a AtomicBool,
        remaining: usize,
    ) -> Result<Self, NativePreparationError> {
        let maximum = remaining.min(MAX_CONFIGURATION_BYTES);
        check_limit(
            "native preparation metadata bytes",
            maximum,
            size_of::<Self>(),
        )?;
        if !std::ptr::eq(plan.configuration(), observations.plan().configuration())
            || plan.stage_directory() != observations.plan().stage_directory()
        {
            return Err(LoadError::Changed.into());
        }
        observations.check_canonical_locations(plan.locations())?;
        cancelled(cancellation)?;
        let host = ObservedNativeHost::observe(plan, maximum - size_of::<Self>())?;
        let mut result = Self {
            plan,
            observations,
            cancellation,
            host,
            compile_trace: None,
            link_trace: None,
            maximum,
            state: State::Ready,
        };
        result.validate(false)?;
        result.compile_trace = Some(result.probe(DriverStage::Compile)?);
        result.validate(false)?;
        result.link_trace = Some(result.probe(DriverStage::Link)?);
        result.validate(false)?;
        Ok(result)
    }
    pub fn metadata_bytes(&self) -> usize {
        size_of::<Self>()
    }
    fn remaining(&self) -> usize {
        self.maximum - self.metadata_bytes()
    }
    fn validate(&mut self, contents: bool) -> Result<(), NativePreparationError> {
        cancelled(self.cancellation)?;
        self.host.revalidate(self.remaining())?;
        if contents {
            self.observations
                .revalidate_with_scratch(self.remaining())?;
        } else {
            self.observations
                .revalidate_revisions_with_scratch(self.remaining())?;
        }
        cancelled(self.cancellation)
    }
    fn probe(&self, stage: DriverStage) -> Result<CheckedDriverTrace<'a>, NativePreparationError> {
        let (report, scratch) = invoke(
            self.plan,
            stage,
            NativePhase::Probe,
            self.cancellation,
            self.remaining(),
        )?;
        Ok(check_driver_trace(
            self.plan,
            stage,
            &report.stdout.prefix,
            &report.process.stderr.prefix,
            self.remaining()
                .saturating_sub(scratch)
                .saturating_sub(report.metadata_bytes()),
        )?)
    }
    pub fn run_compile(&mut self) -> Result<(), NativePreparationError> {
        if self.state != State::Ready {
            self.state = State::Failed;
            return Err(NativePreparationError::State);
        }
        self.state = State::Failed;
        self.validate(false)?;
        invoke(
            self.plan,
            DriverStage::Compile,
            NativePhase::Execution,
            self.cancellation,
            self.remaining(),
        )?;
        self.validate(false)?;
        self.state = State::Compiled;
        Ok(())
    }
    pub fn run_link(&mut self) -> Result<(), NativePreparationError> {
        if self.state != State::Compiled {
            self.state = State::Failed;
            return Err(NativePreparationError::State);
        }
        self.state = State::Failed;
        self.validate(false)?;
        self.link_trace = Some(self.probe(DriverStage::Link)?);
        self.validate(false)?;
        invoke(
            self.plan,
            DriverStage::Link,
            NativePhase::Execution,
            self.cancellation,
            self.remaining(),
        )?;
        self.validate(false)?;
        self.state = State::Linked;
        Ok(())
    }
    pub fn revalidate(&mut self) -> Result<(), NativePreparationError> {
        if self.state != State::Linked {
            self.state = State::Failed;
            return Err(NativePreparationError::State);
        }
        self.state = State::Failed;
        self.validate(true)?;
        self.state = State::Linked;
        Ok(())
    }
}
fn cancelled(cancellation: &AtomicBool) -> Result<(), NativePreparationError> {
    if cancellation.load(Ordering::Acquire) {
        Err(NativePreparationError::Cancelled)
    } else {
        Ok(())
    }
}
fn selected<'a>(plan: &'a BoundNativePlan<'_>, stage: DriverStage) -> &'a BoundCommand {
    match stage {
        DriverStage::Compile => plan.compile(),
        DriverStage::Link => plan.link(),
    }
}

/// Conservative opaque std Command/spawn scratch for the pinned Rust 1.96 Unix
/// implementation. The preparation card derives these coefficients from std.
fn command_bytes(plan: &BoundNativePlan<'_>, stage: DriverStage, phase: NativePhase) -> usize {
    let command = selected(plan, stage);
    let program = command
        .executable()
        .as_os_str()
        .as_bytes()
        .len()
        .saturating_add(1);
    let arguments = command.arguments().iter().fold(
        if phase == NativePhase::Probe {
            5usize
        } else {
            0
        },
        |total, arg| total.saturating_add(arg.as_bytes().len()).saturating_add(1),
    );
    let cwd = plan
        .working_directory()
        .as_os_str()
        .as_bytes()
        .len()
        .saturating_add(1);
    let env = plan.environment().iter().fold(0usize, |total, row| {
        total
            .saturating_add(row.name().as_bytes().len())
            .saturating_add(row.value().as_bytes().len())
            .saturating_add(2)
    });
    let m = plan.environment().len();
    let n = command
        .arguments()
        .len()
        .saturating_add(usize::from(phase == NativePhase::Probe));
    size_of::<Command>()
        .saturating_add(
            4usize.saturating_mul(
                2usize
                    .saturating_mul(program)
                    .saturating_add(arguments)
                    .saturating_add(cwd),
            ),
        )
        .saturating_add(8usize.saturating_mul(env))
        .saturating_add(4096usize.saturating_mul(m.saturating_add(1)))
        .saturating_add(
            4usize
                .saturating_mul(n.saturating_add(m).saturating_add(3))
                .saturating_mul(size_of::<*const u8>()),
        )
}
fn command(
    plan: &BoundNativePlan<'_>,
    stage: DriverStage,
    phase: NativePhase,
    remaining: usize,
) -> Result<(Command, usize), LoadError> {
    let bytes = command_bytes(plan, stage, phase);
    check_limit(
        "native command scratch bytes",
        remaining.min(MAX_CONFIGURATION_BYTES),
        bytes,
    )?;
    let selected = selected(plan, stage);
    let mut command = Command::new(selected.executable());
    command
        .args(selected.arguments())
        .env_clear()
        .current_dir(plan.working_directory());
    for row in plan.environment() {
        command.env(row.name(), row.value());
    }
    if phase == NativePhase::Probe {
        command.arg("-###");
    }
    Ok((command, bytes))
}
fn invoke(
    plan: &BoundNativePlan<'_>,
    stage: DriverStage,
    phase: NativePhase,
    cancellation: &AtomicBool,
    remaining: usize,
) -> Result<(test_process::ProbeReport, usize), NativePreparationError> {
    cancelled(cancellation)?;
    let (command, scratch) = command(plan, stage, phase, remaining)?;
    let report =
        test_process::run_probe(command, cancellation, 0, OUTPUT_BYTES, remaining - scratch)
            .map_err(|error| match error {
                ProbeError::Io(error) => NativePreparationError::Io {
                    stage,
                    phase,
                    error,
                },
                ProbeError::Limit(limit) => {
                    NativePreparationError::Input(LoadError::Configuration(ConfigurationError {
                        kind: ConfigurationErrorKind::Limit,
                        field: limit.resource,
                        detail: "native probe exceeds its admitted allowance",
                        limit: Some(limit),
                    }))
                }
            })?;
    let process = &report.process;
    if process.spawned
        && !process.cancelled
        && process.exit_code == Some(0)
        && process.signal.is_none()
        && process.fault.is_none()
        && process.settlement.leader_reaped
        && process.settlement.group_absent
    {
        Ok((report, scratch))
    } else {
        let process = report.process;
        Err(NativePreparationError::Process(NativeProcessFailure {
            stage,
            phase,
            spawned: process.spawned,
            cancelled: process.cancelled,
            exit_code: process.exit_code,
            signal: process.signal,
            fault: process.fault,
            settlement: process.settlement,
        }))
    }
}

#[cfg(test)]
mod tests;
