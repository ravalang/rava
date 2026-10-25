//! Narrow descriptor/process boundary. Owned descriptors are duplicated above
//! the fixed inheritance range before spawn; pre_exec only performs async-signal-
//! safe dup2/close/fcntl calls. Every returned descriptor immediately gains an owner.
#![allow(unsafe_code)]
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::process::{CommandExt, ExitStatusExt},
    },
    process::{Child, ChildStderr, ChildStdout, ExitStatus, Stdio},
    sync::atomic::{AtomicI32, Ordering},
    time::Instant,
};

const CAPSULE: RawFd = 3;
const STATE: RawFd = 4;
const CONTROL: RawFd = 5;
const TERM_GRACE: Duration = Duration::from_millis(200);
const REAP_LIMIT: Duration = Duration::from_secs(5);

#[path = "admission.rs"]
mod admission;
#[path = "tool.rs"]
pub(super) mod tool;

static SIGNAL_OWNER: AtomicBool = AtomicBool::new(false);
static SIGNAL_CANCELLED: AtomicBool = AtomicBool::new(false);
static RECEIVED_SIGNAL: AtomicI32 = AtomicI32::new(0);
static SIGNAL_COUNT: AtomicI32 = AtomicI32::new(0);

extern "C" fn cancel_on_signal(signal: libc::c_int) {
    // These lock-free atomics are the complete signal-handler boundary. The
    // supervisor performs control closure, TERM/KILL and reaping normally.
    let _ = RECEIVED_SIGNAL.compare_exchange(0, signal, Ordering::Relaxed, Ordering::Relaxed);
    SIGNAL_CANCELLED.store(true, Ordering::Release);
    SIGNAL_COUNT.fetch_add(1, Ordering::Release);
}

/// Own SIGINT/SIGTERM cancellation for one command. Keep this guard alive until
/// every `run` using its flag has settled; dropping restores both prior actions.
/// A second owner in the same process is rejected before changing any handler.
pub struct SignalCancellation {
    _owner: Option<std::sync::Arc<SignalOwner>>,
}
struct SignalOwner {
    previous: [(libc::c_int, libc::sigaction); 2],
}
static SHARED_SIGNALS: std::sync::Mutex<std::sync::Weak<SignalOwner>> =
    std::sync::Mutex::new(std::sync::Weak::new());
impl SignalCancellation {
    pub fn shared() -> io::Result<Self> {
        let mut shared = SHARED_SIGNALS
            .lock()
            .map_err(|_| io::Error::other("signal owner lock poisoned"))?;
        if let Some(owner) = shared.upgrade() {
            return Ok(Self {
                _owner: Some(owner),
            });
        }
        let owner = std::sync::Arc::new(SignalOwner::install()?);
        *shared = std::sync::Arc::downgrade(&owner);
        Ok(Self {
            _owner: Some(owner),
        })
    }
    pub fn install() -> io::Result<Self> {
        let mut shared = SHARED_SIGNALS
            .lock()
            .map_err(|_| io::Error::other("signal owner lock poisoned"))?;
        let owner = std::sync::Arc::new(SignalOwner::install()?);
        *shared = std::sync::Arc::downgrade(&owner);
        Ok(Self {
            _owner: Some(owner),
        })
    }
    pub fn cancellation(&self) -> &AtomicBool {
        &SIGNAL_CANCELLED
    }
    pub fn signal(&self) -> Option<i32> {
        match RECEIVED_SIGNAL.load(Ordering::Acquire) {
            0 => None,
            s => Some(s),
        }
    }
}
impl Drop for SignalCancellation {
    fn drop(&mut self) {
        // Serialize the final restoration with a new shared owner's installation.
        let _shared = SHARED_SIGNALS.lock().unwrap_or_else(|e| e.into_inner());
        drop(self._owner.take());
    }
}
impl SignalOwner {
    fn install() -> io::Result<Self> {
        if SIGNAL_OWNER
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "test signal cancellation already has an owner",
            ));
        }
        SIGNAL_CANCELLED.store(false, Ordering::Release);
        RECEIVED_SIGNAL.store(0, Ordering::Relaxed);
        SIGNAL_COUNT.store(0, Ordering::Relaxed);
        // Both structs are fully initialized before libc reads them; sigaction
        // writes the saved action only on success. No borrowed pointers escape.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        let mut previous: [(libc::c_int, libc::sigaction); 2] = unsafe { std::mem::zeroed() };
        action.sa_sigaction = cancel_on_signal as *const () as usize;
        action.sa_flags = libc::SA_RESTART;
        unsafe {
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaddset(&mut action.sa_mask, libc::SIGINT);
            libc::sigaddset(&mut action.sa_mask, libc::SIGTERM);
        }
        for (index, signal) in [libc::SIGINT, libc::SIGTERM].into_iter().enumerate() {
            previous[index].0 = signal;
            if unsafe { libc::sigaction(signal, &action, &mut previous[index].1) } < 0 {
                let error = io::Error::last_os_error();
                for (signal, old) in &previous[..index] {
                    unsafe {
                        libc::sigaction(*signal, old, std::ptr::null_mut());
                    }
                }
                SIGNAL_OWNER.store(false, Ordering::Release);
                return Err(error);
            }
        }
        Ok(Self { previous })
    }
}
impl Drop for SignalOwner {
    fn drop(&mut self) {
        for (signal, old) in &self.previous {
            // The signal numbers and saved actions were accepted by sigaction
            // when this exclusive owner installed them.
            unsafe {
                libc::sigaction(*signal, old, std::ptr::null_mut());
            }
        }
        SIGNAL_OWNER.store(false, Ordering::Release);
    }
}

/// Keep the launcher alive while its native application drains after termination.
/// Only the owned child is signalled; a second interruption forces its exit.
pub fn native_status(command: &mut Command) -> io::Result<ExitStatus> {
    let signals = SignalCancellation::shared()?;
    let mut child = command.spawn()?;
    let mut delivered = false;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => (),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        }
        if !delivered {
            if let Some(signal) = signals.signal() {
                // A live, unreaped child retains this PID until this owner waits.
                unsafe {
                    libc::kill(child.id() as libc::pid_t, signal);
                }
                delivered = true;
            }
        } else if SIGNAL_COUNT.load(Ordering::Acquire) > 1 {
            let _ = child.kill();
            return child.wait();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlFrame {
    schema: String,
    version: u32,
    phase: String,
    prepared_digest: String,
    export_digest: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreparationFrame {
    schema: String,
    version: u32,
    prepared_digest: String,
    export_digest: String,
    diagnostics: Vec<serde_json::Value>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultFrame {
    schema: String,
    version: u32,
    export_digest: String,
    test: serde_json::Value,
    assertion: String,
    diagnostics: Vec<serde_json::Value>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreparationFrame2 {
    schema: String,
    version: u32,
    identity_profile: String,
    snapshot: String,
    prepared_digest: String,
    export_digest: String,
    diagnostics: Vec<serde_json::Value>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultFrame2 {
    schema: String,
    version: u32,
    identity_profile: String,
    snapshot: String,
    export_digest: String,
    test: serde_json::Value,
    assertion: String,
    diagnostics: Vec<serde_json::Value>,
}
fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn identity_valid(identity: &ControlIdentity) -> bool {
    rava_source::identity::valid_digest(&identity.prepared_digest)
        && rava_source::identity::valid_digest(&identity.export_digest)
}
fn control(identity: &ControlIdentity, phase: &str) -> io::Result<Vec<u8>> {
    rava_source::canonical::encode(
        &serde_json::json!({"schema":"rava.test-control", "version":1,"phase":phase,"prepared_digest":identity.prepared_digest,"export_digest":identity.export_digest}),
        CONTROL_LIMIT,
    ).map_err(|error| match error {
        rava_source::canonical::Error::Allocation => io::Error::from(io::ErrorKind::OutOfMemory),
        _ => invalid("cannot encode canonical control frame"),
    })
}
fn check_control(bytes: &[u8], identity: &ControlIdentity, phase: &str) -> bool {
    if bytes.len() > CONTROL_LIMIT {
        return false;
    }
    let Ok(frame) = serde_json::from_slice::<ControlFrame>(bytes) else {
        return false;
    };
    frame.schema == "rava.test-control"
        && frame.version == 1
        && frame.phase == phase
        && frame.prepared_digest == identity.prepared_digest
        && frame.export_digest == identity.export_digest
}
fn check_preparation(bytes: &[u8], identity: &ControlIdentity) -> bool {
    if bytes.is_empty() || bytes.len() > STATE_LIMIT {
        return false;
    }
    if let Ok(frame) = serde_json::from_slice::<PreparationFrame>(bytes) {
        let _ = frame.diagnostics;
        frame.schema == "rava.test-preparation"
            && frame.version == 1
            && frame.prepared_digest == identity.prepared_digest
            && frame.export_digest == identity.export_digest
    } else if let Ok(frame) = serde_json::from_slice::<PreparationFrame2>(bytes) {
        let _ = frame.diagnostics;
        frame.schema == "rava.test-preparation"
            && frame.version == 2
            && frame.identity_profile == "resolved-v2"
            && rava_source::identity::valid_digest(&frame.snapshot)
            && frame.prepared_digest == identity.prepared_digest
            && frame.export_digest == identity.export_digest
    } else {
        false
    }
}
fn check_result(bytes: &[u8], identity: &ControlIdentity) -> bool {
    if bytes.is_empty() || bytes.len() > STATE_LIMIT {
        return false;
    }
    if let Ok(frame) = serde_json::from_slice::<ResultFrame>(bytes) {
        let _ = (frame.test, frame.diagnostics);
        frame.schema == "rava.test-result"
            && frame.version == 1
            && frame.export_digest == identity.export_digest
            && matches!(
                frame.assertion.as_str(),
                "passed" | "failed" | "not_observed"
            )
    } else if let Ok(frame) = serde_json::from_slice::<ResultFrame2>(bytes) {
        let _ = (frame.test, frame.diagnostics);
        frame.schema == "rava.test-result"
            && frame.version == 2
            && frame.identity_profile == "resolved-v2"
            && rava_source::identity::valid_digest(&frame.snapshot)
            && frame.export_digest == identity.export_digest
            && matches!(
                frame.assertion.as_str(),
                "passed" | "failed" | "not_observed"
            )
    } else {
        false
    }
}
fn flags(fd: RawFd, operation: libc::c_int) -> io::Result<libc::c_int> {
    let result = unsafe { libc::fcntl(fd, operation) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}
fn set_flags(fd: RawFd, operation: libc::c_int, value: libc::c_int) -> io::Result<()> {
    if unsafe { libc::fcntl(fd, operation, value) } < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn nonblocking(fd: RawFd) -> io::Result<()> {
    set_flags(
        fd,
        libc::F_SETFL,
        flags(fd, libc::F_GETFL)? | libc::O_NONBLOCK,
    )
}
fn readonly(file: &File) -> io::Result<()> {
    if flags(file.as_raw_fd(), libc::F_GETFL)? & libc::O_ACCMODE != libc::O_RDONLY {
        return Err(invalid("capsule descriptor must be read-only"));
    }
    Ok(())
}
pub(crate) fn duplicate(fd: RawFd) -> io::Result<OwnedFd> {
    let copied = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10) };
    if copied < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(copied) })
    }
}
pub(crate) fn pipe() -> io::Result<(File, File)> {
    let mut raw = [-1; 2];
    if unsafe { libc::pipe(raw.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let ends = unsafe { (File::from_raw_fd(raw[0]), File::from_raw_fd(raw[1])) };
    for end in [&ends.0, &ends.1] {
        set_flags(end.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC)?;
    }
    Ok(ends)
}
fn frame_write(writer: &mut impl Write, bytes: &[u8], maximum: usize) -> io::Result<()> {
    if bytes.is_empty() || bytes.len() > maximum {
        return Err(invalid("test frame exceeds its encoded byte limit"));
    }
    writer.write_all(&(bytes.len() as u32).to_be_bytes())?;
    writer.write_all(bytes)
}
fn frame_read(reader: &mut File, maximum: usize) -> io::Result<Option<Vec<u8>>> {
    let mut header = [0u8; 4];
    match reader.read(&mut header[..1])? {
        0 => return Ok(None),
        1 => {}
        _ => unreachable!(),
    }
    reader.read_exact(&mut header[1..])?;
    let length = u32::from_be_bytes(header) as usize;
    if length == 0 || length > maximum {
        return Err(invalid("test frame exceeds its encoded byte limit"));
    }
    let mut body = Vec::new();
    body.try_reserve_exact(length)
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
    body.resize(length, 0);
    reader.read_exact(&mut body)?;
    Ok(Some(body))
}

/// Called only by the private worker entry, before any descendant can spawn.
/// The capsule is immutable input; state/control are never application stdio.
pub struct WorkerChannels {
    pub capsule: File,
    state: Option<File>,
    control: File,
    started: bool,
    finished: bool,
}
impl WorkerChannels {
    pub fn inherit() -> io::Result<Self> {
        // Validate all raw descriptors before transferring their ownership.
        for (fd, mode) in [
            (CAPSULE, libc::O_RDONLY),
            (STATE, libc::O_WRONLY),
            (CONTROL, libc::O_RDONLY),
        ] {
            if flags(fd, libc::F_GETFL)? & libc::O_ACCMODE != mode {
                return Err(invalid("wrong inherited test descriptor mode"));
            }
            set_flags(
                fd,
                libc::F_SETFD,
                flags(fd, libc::F_GETFD)? | libc::FD_CLOEXEC,
            )?;
        }
        Ok(unsafe {
            Self {
                capsule: File::from_raw_fd(CAPSULE),
                state: Some(File::from_raw_fd(STATE)),
                control: File::from_raw_fd(CONTROL),
                started: false,
                finished: false,
            }
        })
    }
    pub fn ready_and_wait_start(&mut self, identity: &ControlIdentity) -> io::Result<bool> {
        if self.started || self.finished || !identity_valid(identity) {
            return Err(invalid("worker phase or identity mismatch"));
        }
        frame_write(
            self.state.as_mut().unwrap(),
            &control(identity, "ready")?,
            CONTROL_LIMIT,
        )?;
        let Some(start) = frame_read(&mut self.control, CONTROL_LIMIT)? else {
            self.finished = true;
            return Ok(false);
        };
        if !check_control(&start, identity, "start") {
            return Err(invalid("invalid START frame"));
        }
        nonblocking(self.control.as_raw_fd())?;
        self.started = true;
        if self.control_cancelled()? {
            self.finished = true;
            return Ok(false);
        }
        Ok(true)
    }
    /// Poll after START, including during ordinary runtime cancellation checks.
    /// EOF requests cancellation; repeated START/trailing control bytes fault.
    pub fn control_cancelled(&mut self) -> io::Result<bool> {
        if !self.started {
            return Err(invalid("control polled before START"));
        }
        let mut extra = [0u8; 1];
        match self.control.read(&mut extra) {
            Ok(0) => Ok(true),
            Ok(_) => Err(invalid("extra control bytes")),
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock
                    || error.kind() == io::ErrorKind::Interrupted =>
            {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }
    pub fn preparation_failure(
        &mut self,
        identity: &ControlIdentity,
        bytes: &[u8],
    ) -> io::Result<()> {
        if self.started || self.finished || !check_preparation(bytes, identity) {
            return Err(invalid("invalid preparation failure"));
        }
        self.finished = true;
        let mut state = self.state.take().unwrap();
        frame_write(&mut state, bytes, STATE_LIMIT)
    }
    pub fn result(&mut self, identity: &ControlIdentity, bytes: &[u8]) -> io::Result<()> {
        if !self.started || self.finished || !check_result(bytes, identity) {
            return Err(invalid("invalid RESULT frame"));
        }
        self.finished = true;
        let mut state = self.state.take().unwrap();
        frame_write(&mut state, bytes, STATE_LIMIT)
    }
}

#[derive(Default)]
struct Decoder {
    header: [u8; 4],
    header_bytes: usize,
    body: Vec<u8>,
    body_bytes: usize,
}
impl Decoder {
    fn read(
        &mut self,
        file: &mut File,
        mut admission: Option<&mut admission::Budget>,
    ) -> io::Result<(Option<Vec<u8>>, bool)> {
        loop {
            if self.header_bytes < 4 {
                match file.read(&mut self.header[self.header_bytes..]) {
                    Ok(0) => {
                        if self.header_bytes != 0 {
                            return Err(invalid("partial state header"));
                        }
                        return Ok((None, true));
                    }
                    Ok(n) => self.header_bytes += n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok((None, false)),
                    Err(e) => return Err(e),
                }
                if self.header_bytes < 4 {
                    continue;
                }
                let length = u32::from_be_bytes(self.header) as usize;
                if length == 0 || length > STATE_LIMIT {
                    return Err(invalid("state frame exceeds encoded byte limit"));
                }
                if let Some(budget) = admission.as_deref_mut() {
                    budget.vector(&mut self.body, length)?;
                } else {
                    self.body
                        .try_reserve_exact(length)
                        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
                }
                self.body.resize(length, 0);
            }
            match file.read(&mut self.body[self.body_bytes..]) {
                Ok(0) => return Err(invalid("partial state body")),
                Ok(n) => self.body_bytes += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok((None, false)),
                Err(e) => return Err(e),
            }
            if self.body_bytes == self.body.len() {
                self.header_bytes = 0;
                self.body_bytes = 0;
                return Ok((Some(std::mem::take(&mut self.body)), false));
            }
        }
    }
}
fn capture(reader: &mut impl Read, capture: &mut Capture) -> io::Result<bool> {
    let mut bytes = [0u8; 8192];
    // Fair bounded batches keep a noisy stream from delaying state/deadline reads.
    for _ in 0..4 {
        match reader.read(&mut bytes) {
            Ok(0) => return Ok(true),
            Ok(n) => {
                capture.observed_bytes = capture
                    .observed_bytes
                    .checked_add(n as u64)
                    .ok_or_else(|| invalid("console byte count overflow"))?;
                let keep = n.min(OUTPUT_LIMIT.saturating_sub(capture.prefix.len()));
                capture.prefix.extend_from_slice(&bytes[..keep]);
                capture.exceeded |= capture.observed_bytes > OUTPUT_LIMIT as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}
fn group(pid: u32, signal: i32) -> io::Result<bool> {
    if unsafe { libc::kill(-(pid as libc::pid_t), signal) } == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        Ok(false)
    } else if signal == 0 && error.raw_os_error() == Some(libc::EPERM) {
        // A presence probe cannot prove absence from EPERM. Darwin can return
        // it while only exited members remain in the group.
        Ok(true)
    } else {
        Err(error)
    }
}
struct OwnedChild {
    child: Child,
    settled: bool,
}
impl OwnedChild {
    /// The worker has recorded its complete bounded settlement attempts. Tool
    /// owners retain their existing policy for this shared fallback guard.
    fn disarm_fallback(&mut self) {
        self.settled = true;
    }
}
impl Drop for OwnedChild {
    fn drop(&mut self) {
        if !self.settled {
            let _ = group(self.child.id(), libc::SIGKILL);
            let _ = self.child.kill();
            let end = Instant::now() + REAP_LIMIT;
            while Instant::now() < end {
                if self.child.try_wait().ok().flatten().is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

fn empty_report() -> ProcessReport {
    ProcessReport {
        preparation_failure: None,
        result: None,
        stdout: Capture::default(),
        stderr: Capture::default(),
        duration: None,
        exit_code: None,
        signal: None,
        fault: None,
        settlement: Settlement::default(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    TakeStdout,
    TakeStderr,
    StateNonblocking,
    StdoutNonblocking,
    StderrNonblocking,
    CaptureStdout,
    CaptureStderr,
    StartConstruction,
    StartWrite,
    Wait,
    Poll,
}
/// Production operations have no state. Tests own fixed per-invocation failure
/// controls, rather than changing process-global state around real children.
#[derive(Default)]
struct Operations {
    #[cfg(test)]
    failure: Option<InjectedFailure>,
    #[cfg(test)]
    partial_start: Option<usize>,
    #[cfg(test)]
    triggered: bool,
}
#[cfg(test)]
#[derive(Clone, Copy)]
enum FailurePhase {
    BeforeStart,
    AfterStart,
    Retained,
    Faulted,
}
#[cfg(test)]
struct InjectedFailure {
    operation: Operation,
    phase: FailurePhase,
    kind: io::ErrorKind,
}
impl Operations {
    fn check(
        &mut self,
        operation: Operation,
        started: bool,
        report: &ProcessReport,
    ) -> io::Result<()> {
        #[cfg(test)]
        if self.failure.as_ref().is_some_and(|failure| {
            failure.operation == operation
                && match failure.phase {
                    FailurePhase::BeforeStart => !started,
                    FailurePhase::AfterStart => started,
                    FailurePhase::Faulted => report.fault.is_some(),
                    FailurePhase::Retained => {
                        report.result.is_some()
                            && report
                                .stdout
                                .prefix
                                .windows(b"retained stdout\n".len())
                                .any(|bytes| bytes == b"retained stdout\n")
                            && report
                                .stderr
                                .prefix
                                .windows(b"retained stderr\n".len())
                                .any(|bytes| bytes == b"retained stderr\n")
                    }
                }
        }) {
            let failure = self.failure.take().expect("selected injected operation");
            self.triggered = true;
            return Err(io::Error::from(failure.kind));
        }
        let _ = (operation, started, report);
        Ok(())
    }
    fn write_start(&mut self, control: &mut File, bytes: &[u8]) -> io::Result<()> {
        #[cfg(test)]
        if let Some(remaining) = self.partial_start.take() {
            self.triggered = true;
            return frame_write(
                &mut PartialStart { control, remaining },
                bytes,
                CONTROL_LIMIT,
            );
        }
        frame_write(control, bytes, CONTROL_LIMIT)
    }
}
#[cfg(test)]
struct PartialStart<'a> {
    control: &'a mut File,
    remaining: usize,
}
#[cfg(test)]
impl Write for PartialStart<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.remaining == 0 {
            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        }
        let written = self
            .control
            .write(&bytes[..bytes.len().min(self.remaining)])?;
        self.remaining -= written;
        Ok(written)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.control.flush()
    }
}
#[cfg(test)]
const PARTIAL_START_WORKSPACE: usize = std::mem::size_of::<PartialStart<'static>>();
#[cfg(not(test))]
const PARTIAL_START_WORKSPACE: usize = 0;

fn io_fault(report: &mut ProcessReport, error: io::Error) {
    report.fault.get_or_insert(Fault::Io(error.kind()));
}
// Command backing/spawn storage belongs to the caller. This is the process
// owner's fixed Rust workspace, plus its largest live byte scratch buffers.
// The final 256 bytes cover fixed parser-error and spawn bookkeeping storage;
// escaped-string backing storage is admitted separately for each envelope.
const WORKSPACE: usize = std::mem::size_of::<(
    admission::Budget,
    Decoder,
    OwnedChild,
    [File; 4],
    Option<ChildStdout>,
    Option<ChildStderr>,
    [OwnedFd; 3],
    [RawFd; 3],
    Option<File>,
    [Option<Instant>; 4],
    Option<ExitStatus>,
    [libc::pollfd; 3],
    [bool; 3],
    [usize; 4],
    [u8; 4],
    Operations,
)>() + std::mem::size_of::<admission::ControlBytes>()
    + PARTIAL_START_WORKSPACE
    + 8192
    + 256;

pub(super) fn run(
    command: Command,
    capsule: &File,
    identity: &ControlIdentity,
    timeout: Duration,
    cancellation: &AtomicBool,
    mut validate: impl FnMut(FrameKind, &[u8]) -> Result<(), &'static str>,
) -> io::Result<ProcessReport> {
    run_with(
        command,
        capsule,
        identity,
        timeout,
        cancellation,
        None,
        |kind, bytes, _| validate(kind, bytes).map_err(WorkerValidationError::Invalid),
    )
}
pub(super) fn run_admitted(
    command: Command,
    capsule: &File,
    identity: &ControlIdentity,
    timeout: Duration,
    cancellation: &AtomicBool,
    remaining: usize,
    validate: impl FnMut(FrameKind, &[u8], usize) -> Result<(), WorkerValidationError>,
) -> Result<WorkerReport, WorkerError> {
    run_admitted_with_operations(
        command,
        capsule,
        identity,
        timeout,
        cancellation,
        remaining,
        &mut Operations::default(),
        validate,
    )
}
#[allow(clippy::too_many_arguments)]
fn run_admitted_with_operations(
    command: Command,
    capsule: &File,
    identity: &ControlIdentity,
    timeout: Duration,
    cancellation: &AtomicBool,
    remaining: usize,
    operations: &mut Operations,
    validate: impl FnMut(FrameKind, &[u8], usize) -> Result<(), WorkerValidationError>,
) -> Result<WorkerReport, WorkerError> {
    let mut budget = admission::Budget::new(remaining)?;
    if cancellation.load(Ordering::Acquire) {
        let mut report = empty_report();
        report.fault = Some(Fault::Cancelled);
        report.settlement.group_absent = true;
        return Ok(budget.finish(report));
    }
    if let Err(error) = budget.reserve(WORKSPACE) {
        return Err(budget
            .limit
            .take()
            .map_or(WorkerError::Io(error), WorkerError::Limit));
    }
    match run_with_operations(
        command,
        capsule,
        identity,
        timeout,
        cancellation,
        Some(&mut budget),
        operations,
        validate,
    ) {
        Ok(report) => Ok(budget.finish(report)),
        Err(error) => Err(budget
            .limit
            .take()
            .map_or(WorkerError::Io(error), WorkerError::Limit)),
    }
}
fn checked_frame(
    admission: &mut Option<&mut admission::Budget>,
    bytes: &[u8],
    identity: &ControlIdentity,
    shape: admission::Shape,
) -> bool {
    if let Some(budget) = admission.as_deref_mut() {
        budget.shape(bytes, identity, shape)
    } else {
        match shape {
            admission::Shape::Ready => check_control(bytes, identity, "ready"),
            admission::Shape::Preparation => check_preparation(bytes, identity),
            admission::Shape::Result => check_result(bytes, identity),
        }
    }
}
fn validation_error(
    admission: &mut Option<&mut admission::Budget>,
    error: WorkerValidationError,
) -> &'static str {
    if let Some(budget) = admission.as_deref_mut() {
        budget.validation(error)
    } else {
        match error {
            WorkerValidationError::Invalid(message) => message,
            WorkerValidationError::Limit(_) => "test validation metadata limit",
        }
    }
}

fn run_with(
    command: Command,
    capsule: &File,
    identity: &ControlIdentity,
    timeout: Duration,
    cancellation: &AtomicBool,
    admission: Option<&mut admission::Budget>,
    validate: impl FnMut(FrameKind, &[u8], usize) -> Result<(), WorkerValidationError>,
) -> io::Result<ProcessReport> {
    run_with_operations(
        command,
        capsule,
        identity,
        timeout,
        cancellation,
        admission,
        &mut Operations::default(),
        validate,
    )
}
#[allow(clippy::too_many_arguments)]
fn run_with_operations(
    mut command: Command,
    capsule: &File,
    identity: &ControlIdentity,
    timeout: Duration,
    cancellation: &AtomicBool,
    mut admission: Option<&mut admission::Budget>,
    operations: &mut Operations,
    mut validate: impl FnMut(FrameKind, &[u8], usize) -> Result<(), WorkerValidationError>,
) -> io::Result<ProcessReport> {
    readonly(capsule)?;
    if !identity_valid(identity)
        || timeout < Duration::from_millis(1)
        || timeout > Duration::from_millis(3_600_000)
    {
        return Err(invalid("invalid test identity or execution timeout"));
    }
    let base = admission.as_ref().map_or(0, |budget| budget.used());
    let mut report = empty_report();
    for capture in [&mut report.stdout, &mut report.stderr] {
        if let Some(budget) = admission.as_deref_mut() {
            budget.vector(&mut capture.prefix, OUTPUT_LIMIT)?;
        } else {
            capture
                .prefix
                .try_reserve_exact(OUTPUT_LIMIT)
                .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        }
    }
    let (mut state, state_writer) = pipe()?;
    let (control_reader, control_writer) = pipe()?;
    let inherited = [
        duplicate(capsule.as_raw_fd())?,
        duplicate(state_writer.as_raw_fd())?,
        duplicate(control_reader.as_raw_fd())?,
    ];
    let raw = inherited.each_ref().map(AsRawFd::as_raw_fd);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    // The duplicate source FDs are disjoint from 3..5 and from stdio. CLOEXEC on
    // every other owned end closes parent-only channels when exec succeeds.
    unsafe {
        command.pre_exec(move || {
            for (source, target) in raw.into_iter().zip([CAPSULE, STATE, CONTROL]) {
                if libc::dup2(source, target) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            for source in raw {
                libc::close(source);
            }
            Ok(())
        });
    }
    let mut owned = OwnedChild {
        child: command.spawn()?,
        settled: false,
    };
    if let Some(budget) = admission.as_deref_mut() {
        budget.spawned = true;
    }
    drop(inherited);
    drop(state_writer);
    drop(control_reader);
    let mut control = Some(control_writer);
    let mut stdout = match operations
        .check(Operation::TakeStdout, false, &report)
        .and_then(|()| {
            owned
                .child
                .stdout
                .take()
                .ok_or_else(|| invalid("missing stdout pipe"))
        }) {
        Ok(stdout) => Some(stdout),
        Err(error) => {
            io_fault(&mut report, error);
            drop(owned.child.stdout.take());
            None
        }
    };
    let mut stderr = match operations
        .check(Operation::TakeStderr, false, &report)
        .and_then(|()| {
            owned
                .child
                .stderr
                .take()
                .ok_or_else(|| invalid("missing stderr pipe"))
        }) {
        Ok(stderr) => Some(stderr),
        Err(error) => {
            io_fault(&mut report, error);
            drop(owned.child.stderr.take());
            None
        }
    };
    let mut state_eof = false;
    if let Err(error) = operations
        .check(Operation::StateNonblocking, false, &report)
        .and_then(|()| nonblocking(state.as_raw_fd()))
    {
        io_fault(&mut report, error);
        state_eof = true;
    }
    if let Some(pipe) = &stdout
        && let Err(error) = operations
            .check(Operation::StdoutNonblocking, false, &report)
            .and_then(|()| nonblocking(pipe.as_raw_fd()))
    {
        io_fault(&mut report, error);
        drop(stdout.take());
    }
    if let Some(pipe) = &stderr
        && let Err(error) = operations
            .check(Operation::StderrNonblocking, false, &report)
            .and_then(|()| nonblocking(pipe.as_raw_fd()))
    {
        io_fault(&mut report, error);
        drop(stderr.take());
    }
    let mut decoder = Decoder::default();
    let (mut stdout_eof, mut stderr_eof) = (stdout.is_none(), stderr.is_none());
    let mut started = None;
    let mut status: Option<ExitStatus> = None;
    let mut abort_at = None;
    let mut leader_exited_at = None;
    let mut preparation_terminal_at = None;
    loop {
        if !stdout_eof {
            match operations
                .check(Operation::CaptureStdout, started.is_some(), &report)
                .and_then(|()| {
                    capture(
                        stdout.as_mut().expect("usable stdout pipe"),
                        &mut report.stdout,
                    )
                }) {
                Ok(eof) => stdout_eof = eof,
                Err(error) => {
                    io_fault(&mut report, error);
                    stdout_eof = true;
                    drop(stdout.take());
                }
            }
        }
        if !stderr_eof {
            match operations
                .check(Operation::CaptureStderr, started.is_some(), &report)
                .and_then(|()| {
                    capture(
                        stderr.as_mut().expect("usable stderr pipe"),
                        &mut report.stderr,
                    )
                }) {
                Ok(eof) => stderr_eof = eof,
                Err(error) => {
                    io_fault(&mut report, error);
                    stderr_eof = true;
                    drop(stderr.take());
                }
            }
        }
        if report.fault.is_none() {
            if cancellation.load(Ordering::Acquire) {
                report.fault = Some(Fault::Cancelled);
            } else if report.stdout.exceeded {
                report.fault = Some(Fault::OutputLimit(Stream::Stdout));
            } else if report.stderr.exceeded {
                report.fault = Some(Fault::OutputLimit(Stream::Stderr));
            } else if started.is_some_and(|at: Instant| at.elapsed() >= timeout) {
                report.fault = Some(Fault::Timeout);
            } else if preparation_terminal_at.is_some_and(|at: Instant| at.elapsed() >= REAP_LIMIT)
            {
                // Compilation ended with this terminal frame. Bound only its
                // remaining cleanup, even if the leader has not exited yet.
                report.fault = Some(Fault::Settlement);
            }
        }
        if !state_eof && report.fault.is_none() {
            match decoder.read(&mut state, admission.as_deref_mut()) {
                Ok((frame, eof)) => {
                    state_eof = eof;
                    if let Some(bytes) = frame {
                        if started.is_none() && report.preparation_failure.is_none() {
                            if checked_frame(
                                &mut admission,
                                &bytes,
                                identity,
                                admission::Shape::Ready,
                            ) {
                                let mut premature = [0u8; 1];
                                match state.read(&mut premature) {
                                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                                        let start = (|| {
                                            operations.check(
                                                Operation::StartConstruction,
                                                false,
                                                &report,
                                            )?;
                                            if admission.is_some() {
                                                let bytes =
                                                    admission::ControlBytes::start(identity)?;
                                                operations.check(
                                                    Operation::StartWrite,
                                                    false,
                                                    &report,
                                                )?;
                                                operations.write_start(
                                                    control.as_mut().unwrap(),
                                                    bytes.bytes(),
                                                )
                                            } else {
                                                let bytes = self::control(identity, "start")?;
                                                operations.check(
                                                    Operation::StartWrite,
                                                    false,
                                                    &report,
                                                )?;
                                                operations
                                                    .write_start(control.as_mut().unwrap(), &bytes)
                                            }
                                        })();
                                        match start {
                                            Ok(()) => started = Some(Instant::now()),
                                            Err(error) => io_fault(&mut report, error),
                                        }
                                    }
                                    Err(error) => io_fault(&mut report, error),
                                    _ => {
                                        report.fault =
                                            Some(Fault::Protocol("state data or EOF before START"))
                                    }
                                }
                            } else if checked_frame(
                                &mut admission,
                                &bytes,
                                identity,
                                admission::Shape::Preparation,
                            ) {
                                match validate(
                                    FrameKind::PreparationFailure,
                                    &bytes,
                                    admission
                                        .as_ref()
                                        .map_or(usize::MAX, |budget| budget.remaining()),
                                ) {
                                    Ok(()) => {
                                        report.preparation_failure = Some(bytes);
                                        preparation_terminal_at = Some(Instant::now());
                                        drop(control.take());
                                    }
                                    Err(error) => {
                                        report.fault = Some(Fault::Protocol(validation_error(
                                            &mut admission,
                                            error,
                                        )))
                                    }
                                }
                            } else {
                                report.fault = Some(Fault::Protocol("invalid initial state frame"));
                            }
                        } else if started.is_some()
                            && report.result.is_none()
                            && checked_frame(
                                &mut admission,
                                &bytes,
                                identity,
                                admission::Shape::Result,
                            )
                        {
                            match validate(
                                FrameKind::Result,
                                &bytes,
                                admission
                                    .as_ref()
                                    .map_or(usize::MAX, |budget| budget.remaining()),
                            ) {
                                Ok(()) => report.result = Some(bytes),
                                Err(error) => {
                                    report.fault = Some(Fault::Protocol(validation_error(
                                        &mut admission,
                                        error,
                                    )))
                                }
                            }
                        } else {
                            report.fault =
                                Some(Fault::Protocol("unexpected repeated or out-of-phase frame"));
                        }
                    }
                    if state_eof && report.result.is_none() && report.preparation_failure.is_none()
                    {
                        report.fault =
                            Some(Fault::Protocol("state closed without a complete result"));
                    }
                }
                Err(error) => {
                    report.fault = Some(
                        if error.kind() == io::ErrorKind::InvalidData
                            || error.kind() == io::ErrorKind::UnexpectedEof
                        {
                            Fault::Protocol("invalid or incomplete state framing")
                        } else {
                            Fault::Io(error.kind())
                        },
                    )
                }
            }
        }
        if let Some(budget) = admission.as_deref_mut() {
            if budget.limit.is_some() {
                decoder.body = Vec::new();
                report.fault.get_or_insert(Fault::Protocol(
                    "test worker exceeded its metadata allowance",
                ));
            }
            budget.buffers(base, &report, &decoder);
        }
        if status.is_none() {
            match operations
                .check(Operation::Wait, started.is_some(), &report)
                .and_then(|()| owned.child.try_wait())
            {
                Ok(observed) => status = observed,
                Err(error) => io_fault(&mut report, error),
            }
        }
        if let Some(status) = status {
            let exited_at = leader_exited_at.get_or_insert_with(Instant::now);
            report.exit_code = status.code();
            report.signal = status.signal();
            if !status.success() && report.fault.is_none() {
                report.fault = Some(match status.signal() {
                    Some(signal) => Fault::Signal(signal),
                    None => Fault::Exit(status.code()),
                });
            }
            // Reaping the leader alone does not establish descendant settlement.
            match group(owned.child.id(), 0) {
                Ok(false) => report.settlement.group_absent = true,
                Ok(true) => {
                    // A terminal frame cannot certify cleanup. Residual owned
                    // descendants after the leader exits require settlement,
                    // including a preparation failure with no START timer.
                    if report.preparation_failure.is_some() || report.result.is_some() {
                        report.fault.get_or_insert(Fault::Settlement);
                    }
                }
                Err(error) if error.raw_os_error() == Some(libc::EPERM) => {
                    report.fault.get_or_insert(Fault::Settlement);
                }
                Err(error) => {
                    report.fault.get_or_insert(Fault::Io(error.kind()));
                }
            }
            if state_eof && stdout_eof && stderr_eof && report.settlement.group_absent {
                break;
            }
            if exited_at.elapsed() >= TERM_GRACE + REAP_LIMIT {
                report.fault.get_or_insert(Fault::Settlement);
            }
        }
        if report.fault.is_some() && abort_at.is_none() {
            drop(control.take());
            report.settlement.term_requested = true;
            if group(owned.child.id(), libc::SIGTERM).is_err() {
                report.fault.get_or_insert(Fault::Settlement);
            }
            abort_at = Some(Instant::now());
        }
        if let Some(abort) = abort_at {
            if abort.elapsed() >= TERM_GRACE && !report.settlement.kill_requested {
                report.settlement.kill_requested = true;
                let _ = group(owned.child.id(), libc::SIGKILL);
                if status.is_none() {
                    let _ = owned.child.kill();
                }
            }
            if abort.elapsed() >= TERM_GRACE + REAP_LIMIT {
                break;
            }
            // State is no longer trusted, but bounded reads release writer pressure.
            if !state_eof {
                let mut discard = [0u8; 8192];
                match state.read(&mut discard) {
                    Ok(0) => state_eof = true,
                    Ok(_) => {}
                    Err(error)
                        if error.kind() == io::ErrorKind::WouldBlock
                            || error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => state_eof = true,
                }
            }
        }
        let mut poll = [
            libc::pollfd {
                fd: if state_eof { -1 } else { state.as_raw_fd() },
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: if stdout_eof {
                    -1
                } else {
                    stdout.as_ref().unwrap().as_raw_fd()
                },
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: if stderr_eof {
                    -1
                } else {
                    stderr.as_ref().unwrap().as_raw_fd()
                },
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // A short bounded poll preserves cancellation and monotonic deadline checks.
        let polled = operations
            .check(Operation::Poll, started.is_some(), &report)
            .and_then(|()| {
                if unsafe { libc::poll(poll.as_mut_ptr(), poll.len() as libc::nfds_t, 5) } < 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        if let Err(error) = polled
            && error.kind() != io::ErrorKind::Interrupted
        {
            io_fault(&mut report, error);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    report.settlement.leader_reaped = status.is_some();
    if !report.settlement.leader_reaped || !report.settlement.group_absent {
        report.fault.get_or_insert(Fault::Settlement);
    }
    report.duration = started.map(|start| start.elapsed());
    // Every ordinary return follows the recorded state machine above. Keep Drop
    // armed only for unwinding, where there is no returned process report.
    owned.disarm_fallback();
    Ok(report)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
