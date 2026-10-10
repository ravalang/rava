//! The I/O and work policy a launcher supplies before the `rava.io` and
//! `rava.work` extensions may be installed (Design 63 section 7; Design 112,
//! WP06 increment 3), and the waits and deadlines those extensions use
//! (Design 63 sections 1 and 4).
use super::*;
use crate::process_guard::{GuardError, ProcessGuard};
use std::time::{Duration, Instant};

/// Design 63 section 7's typed policy. Values are positive; an embedding host
/// may narrow a policy and never widen it.
#[derive(Clone, Debug)]
pub struct IOWorkPolicy {
    pub queue_bytes_per_scope: usize,
    pub io_directions_per_task: usize,
    pub call_buffer_bytes: usize,
    pub cleanup_grace: Duration,
    pub process_guard: ProcessGuard,
}

impl IOWorkPolicy {
    /// The release defaults with an explicit cleanup grace and the process's
    /// local watchdog; fails when the watchdog cannot start.
    pub fn release(cleanup_grace: Duration) -> Result<Self, HostError> {
        let process_guard = ProcessGuard::local().map_err(guard_error)?;
        Self::new(
            16 * 1024 * 1024,
            256,
            1024 * 1024,
            cleanup_grace,
            process_guard,
        )
    }

    pub fn new(
        queue_bytes_per_scope: usize,
        io_directions_per_task: usize,
        call_buffer_bytes: usize,
        cleanup_grace: Duration,
        process_guard: ProcessGuard,
    ) -> Result<Self, HostError> {
        if queue_bytes_per_scope == 0
            || io_directions_per_task == 0
            || call_buffer_bytes == 0
            || cleanup_grace.is_zero()
        {
            return Err(HostError::state(
                "install the I/O and work policy",
                "a policy value is zero",
                "Give every limit and the cleanup grace a positive value.",
            ));
        }
        Ok(Self {
            queue_bytes_per_scope,
            io_directions_per_task,
            call_buffer_bytes,
            cleanup_grace,
            process_guard,
        })
    }

    /// Whether `narrower` keeps every value at or below this policy's.
    pub fn admits(&self, narrower: &Self) -> bool {
        narrower.queue_bytes_per_scope <= self.queue_bytes_per_scope
            && narrower.io_directions_per_task <= self.io_directions_per_task
            && narrower.call_buffer_bytes <= self.call_buffer_bytes
            && narrower.cleanup_grace <= self.cleanup_grace
    }
}

fn guard_error(error: GuardError) -> HostError {
    match error {
        GuardError::Startup => HostError::state(
            "start the process settlement guard",
            "the watchdog thread could not start",
            "Run the program where the host can start one more thread.",
        ),
        GuardError::Full => HostError::state(
            "reserve a settlement ticket",
            "every ticket slot is reserved",
            "Settle running work before admitting more.",
        ),
    }
}

/// The process's monotonic origin: Deadline instants count nanoseconds from
/// it, so every host in the process shares one clock and its readings never
/// go backwards.
fn origin() -> Instant {
    static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *ORIGIN.get_or_init(Instant::now)
}

/// A host-issued Deadline: the issuing host's monotonic clock domain and an
/// instant in nanoseconds from the process origin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Deadline {
    pub domain: u64,
    pub instant: u64,
}

/// Design 63's DeadlineIssue, in its validation order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeadlineIssue {
    Denied,
    Unavailable,
    OutOfRange,
}

/// A source Wait after evaluation against the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    Immediate,
    For(u128),
    Until(Deadline),
    Unbounded,
}

/// What an operation may wait for, captured once when it begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectiveWait {
    Immediate,
    Until(Instant),
    Unbounded,
}

/// Why a Wait cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitIssue {
    /// A finite duration beyond the qualified timer range.
    InvalidLimit,
    /// A deadline from another host's clock domain.
    UnsupportedWait,
}

/// The cleanup grace release launchers supply (Design 112).
pub const RELEASE_CLEANUP_GRACE: Duration = Duration::from_secs(2);

/// The largest finite wait the host's timers represent: about 292 years of
/// nanoseconds, the range of a signed 64-bit count.
pub const MAX_WAIT_NANOSECONDS: u128 = i64::MAX as u128;

impl Host {
    /// This host's monotonic clock domain: a Deadline from another domain is
    /// foreign. Task hosts share their parent's domain.
    pub fn clock_domain(&self) -> u64 {
        self.id
    }

    /// Select a fixed monotonic reading, or none; test hosts only.
    pub fn set_monotonic(&mut self, nanoseconds: Option<u64>) -> Result<(), HostError> {
        if !self.test {
            return Err(HostError::state(
                "set fixed monotonic clock",
                "the host uses the process monotonic clock",
                "Create an explicit test host before selecting a fixed reading.",
            ));
        }
        *self.monotonic.lock().unwrap_or_else(|e| e.into_inner()) = nanoseconds;
        Ok(())
    }

    /// Supply the I/O and work policy; a later policy may only narrow it.
    pub fn install_io_work(&mut self, policy: IOWorkPolicy) -> Result<(), HostError> {
        if let Some(current) = &self.io_work
            && !current.admits(&policy)
        {
            return Err(HostError::state(
                "install the I/O and work policy",
                "the new policy widens the installed one",
                "Supply a policy whose values are at most the installed ones.",
            ));
        }
        self.io_work = Some(Arc::new(policy));
        Ok(())
    }

    /// The installed I/O and work policy, if a launcher supplied one.
    pub fn io_work(&self) -> Option<&IOWorkPolicy> {
        self.io_work.as_deref()
    }

    /// Refuse to install a `rava.io` or `rava.work` grant or resource until
    /// the launcher has supplied the policy (Design 63 section 7).
    pub(crate) fn require_io_work(&self, operation: &str) -> Result<&IOWorkPolicy, HostError> {
        self.io_work().ok_or_else(|| {
            HostError::state(
                operation,
                "the launcher supplied no I/O and work policy",
                "Install the I/O and work policy before installing this extension's grants.",
            )
        })
    }

    /// The monotonic reading in nanoseconds from the process origin, or the
    /// test host's fixed reading.
    pub(crate) fn monotonic(&self) -> Option<u64> {
        if self.test {
            return *self.monotonic.lock().unwrap_or_else(|e| e.into_inner());
        }
        u64::try_from(origin().elapsed().as_nanos()).ok()
    }

    /// `deadline after(duration:using:)`: the Clock grant first, then the
    /// monotonic clock, then the range of the exact deadline. `nanoseconds`
    /// is absent when the Duration exceeds 64 bits.
    pub fn deadline_after(
        &self,
        g: Grant,
        nanoseconds: Option<u64>,
    ) -> Result<Deadline, DeadlineIssue> {
        self.entry(g, Kind::Clock)
            .map_err(|_| DeadlineIssue::Denied)?;
        let now = self.monotonic().ok_or(DeadlineIssue::Unavailable)?;
        let instant = nanoseconds
            .and_then(|nanoseconds| now.checked_add(nanoseconds))
            .filter(|instant| u128::from(*instant) <= MAX_WAIT_NANOSECONDS)
            .ok_or(DeadlineIssue::OutOfRange)?;
        Ok(Deadline {
            domain: self.clock_domain(),
            instant,
        })
    }

    /// Capture a Wait once, when the operation begins. For(0) is Immediate; a
    /// policy cap shortens a wait and never lengthens it.
    pub fn effective_wait(
        &self,
        wait: Wait,
        cap: Option<Duration>,
    ) -> Result<EffectiveWait, WaitIssue> {
        let now = Instant::now();
        let capped = |at: Instant| match cap.and_then(|cap| now.checked_add(cap)) {
            Some(limit) if limit < at => limit,
            _ => at,
        };
        match wait {
            Wait::Immediate | Wait::For(0) => Ok(EffectiveWait::Immediate),
            Wait::For(nanoseconds) => {
                if nanoseconds > MAX_WAIT_NANOSECONDS {
                    return Err(WaitIssue::InvalidLimit);
                }
                let duration = Duration::from_nanos(nanoseconds as u64);
                let at = now.checked_add(duration).ok_or(WaitIssue::InvalidLimit)?;
                Ok(EffectiveWait::Until(capped(at)))
            }
            Wait::Until(deadline) => {
                if deadline.domain != self.clock_domain() {
                    return Err(WaitIssue::UnsupportedWait);
                }
                let at = origin()
                    .checked_add(Duration::from_nanos(deadline.instant))
                    .ok_or(WaitIssue::InvalidLimit)?;
                Ok(EffectiveWait::Until(capped(at)))
            }
            Wait::Unbounded => Ok(match cap.and_then(|cap| now.checked_add(cap)) {
                Some(limit) => EffectiveWait::Until(limit),
                None => EffectiveWait::Unbounded,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock_host(reading: Option<u64>) -> (Host, Grant) {
        let mut host = Host::memory();
        host.set_monotonic(reading).unwrap();
        let grant = host
            .grant(Request {
                file_policy: None,
                provider: None,
                name: "clock".into(),
                kind: Kind::Clock,
                root: None,
                maximum: 1,
                persistence: Persistence::Accepted,
            })
            .unwrap();
        (host, grant)
    }

    #[test]
    fn the_release_policy_has_design_63_defaults_and_only_narrows() {
        let policy = IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap();
        assert_eq!(
            (
                policy.queue_bytes_per_scope,
                policy.io_directions_per_task,
                policy.call_buffer_bytes,
                policy.cleanup_grace,
            ),
            (16 * 1024 * 1024, 256, 1024 * 1024, Duration::from_secs(2))
        );
        let guard = policy.process_guard.clone();
        assert!(IOWorkPolicy::new(0, 1, 1, Duration::from_secs(1), guard.clone()).is_err());
        assert!(IOWorkPolicy::new(1, 1, 1, Duration::ZERO, guard.clone()).is_err());
        let mut host = Host::memory();
        assert!(host.io_work().is_none());
        host.install_io_work(policy.clone()).unwrap();
        let narrower = IOWorkPolicy::new(1024, 8, 1024, Duration::from_secs(1), guard).unwrap();
        host.install_io_work(narrower.clone()).unwrap();
        assert!(host.install_io_work(policy).is_err());
        assert_eq!(host.io_work().unwrap().io_directions_per_task, 8);
        // Task hosts inherit the policy.
        assert_eq!(
            host.fork_task()
                .unwrap()
                .io_work()
                .unwrap()
                .call_buffer_bytes,
            1024
        );
    }

    #[test]
    fn deadlines_check_the_grant_then_the_clock_then_the_range() {
        let (host, grant) = clock_host(Some(1_000));
        let deadline = host.deadline_after(grant, Some(500)).unwrap();
        assert_eq!(
            deadline,
            Deadline {
                domain: host.clock_domain(),
                instant: 1_500
            }
        );
        // A foreign or revoked grant is Denied before the clock is read.
        let (other, foreign) = clock_host(None);
        assert_eq!(
            host.deadline_after(foreign, None),
            Err(DeadlineIssue::Denied)
        );
        assert_eq!(
            other.deadline_after(foreign, None),
            Err(DeadlineIssue::Unavailable)
        );
        assert_eq!(
            host.deadline_after(grant, None),
            Err(DeadlineIssue::OutOfRange)
        );
        assert_eq!(
            host.deadline_after(grant, Some(u64::MAX)),
            Err(DeadlineIssue::OutOfRange)
        );
        let mut revoked = host.fork_task().unwrap();
        revoked.revoke(grant).unwrap();
        assert_eq!(
            revoked.deadline_after(grant, Some(1)),
            Err(DeadlineIssue::Denied)
        );
        // A Deadline made before revocation keeps its domain; task hosts share it.
        assert_eq!(revoked.clock_domain(), deadline.domain);
        // A real host reads the process monotonic clock.
        let mut real = Host::real();
        let clock = real
            .grant(Request {
                file_policy: None,
                provider: None,
                name: "clock".into(),
                kind: Kind::Clock,
                root: None,
                maximum: 1,
                persistence: Persistence::Accepted,
            })
            .unwrap();
        let first = real.deadline_after(clock, Some(0)).unwrap();
        let later = real.deadline_after(clock, Some(0)).unwrap();
        assert!(later.instant >= first.instant);
    }

    #[test]
    fn waits_are_captured_once_and_never_lengthened() {
        let (host, grant) = clock_host(Some(0));
        assert_eq!(
            host.effective_wait(Wait::Immediate, None),
            Ok(EffectiveWait::Immediate)
        );
        assert_eq!(
            host.effective_wait(Wait::For(0), None),
            Ok(EffectiveWait::Immediate)
        );
        assert_eq!(
            host.effective_wait(Wait::Unbounded, None),
            Ok(EffectiveWait::Unbounded)
        );
        let before = Instant::now();
        let Ok(EffectiveWait::Until(at)) = host.effective_wait(Wait::For(5_000_000_000), None)
        else {
            panic!("a positive duration waits until a captured instant");
        };
        assert!(at >= before + Duration::from_secs(5));
        assert_eq!(
            host.effective_wait(Wait::For(MAX_WAIT_NANOSECONDS + 1), None),
            Err(WaitIssue::InvalidLimit)
        );
        // A narrower host cap shortens waits and never lengthens one.
        let cap = Some(Duration::from_secs(1));
        let Ok(EffectiveWait::Until(capped)) = host.effective_wait(Wait::For(5_000_000_000), cap)
        else {
            panic!("a capped wait is finite");
        };
        assert!(capped < before + Duration::from_secs(3));
        let Ok(EffectiveWait::Until(short)) =
            host.effective_wait(Wait::For(1_000), Some(Duration::from_secs(60)))
        else {
            panic!("a short wait stays finite");
        };
        assert!(short < Instant::now() + Duration::from_secs(1));
        assert!(matches!(
            host.effective_wait(Wait::Unbounded, cap),
            Ok(EffectiveWait::Until(_))
        ));
        // Same-domain deadlines are accepted; another host's are not.
        let deadline = host.deadline_after(grant, Some(0)).unwrap();
        assert!(matches!(
            host.effective_wait(Wait::Until(deadline), None),
            Ok(EffectiveWait::Until(_))
        ));
        let (other, _) = clock_host(Some(0));
        assert_eq!(
            other.effective_wait(Wait::Until(deadline), None),
            Err(WaitIssue::UnsupportedWait)
        );
    }
}
