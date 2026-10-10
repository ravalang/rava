//! Explicit monotonic clocks and bounded waits (Design 126).
use super::*;
use crate::{process_guard::GuardError, transport::Cancellation};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Issue {
    Denied,
    Unavailable,
    Cancelled,
    InvalidLimit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Domain(Issue),
    Guard(GuardError),
}
impl From<Issue> for Failure {
    fn from(value: Issue) -> Self {
        Self::Domain(value)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Schedule {
    pub domain: u64,
    pub next: u64,
    pub interval: u64,
    pub skip: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tick {
    pub schedule: Schedule,
    pub missed: u64,
}
fn valid(value: Option<u64>) -> Result<u64, Issue> {
    value
        .filter(|n| u128::from(*n) <= crate::MAX_WAIT_NANOSECONDS)
        .ok_or(Issue::InvalidLimit)
}
impl Host {
    pub fn timer_read(&self, grant: Grant, domain: Option<u64>) -> Result<u64, Issue> {
        self.entry(grant, Kind::Clock).map_err(|_| Issue::Denied)?;
        if domain.is_some_and(|domain| domain != self.clock_domain()) {
            return Err(Issue::Denied);
        }
        self.monotonic().ok_or(Issue::Unavailable)
    }
    pub fn timer_ready(&self, grant: Grant, cancellation: &Cancellation) -> Result<(), Issue> {
        self.entry(grant, Kind::Clock).map_err(|_| Issue::Denied)?;
        if cancellation.is_cancelled() {
            Err(Issue::Cancelled)
        } else {
            Ok(())
        }
    }
    pub fn stopwatch(
        &self,
        grant: Grant,
        cancellation: &Cancellation,
    ) -> Result<crate::Deadline, Issue> {
        let instant = self.timer_read(grant, None)?;
        self.timer_ready(grant, cancellation)?;
        Ok(crate::Deadline {
            domain: self.clock_domain(),
            instant,
        })
    }
    pub fn elapsed(
        &self,
        grant: Grant,
        watch: crate::Deadline,
        cancellation: &Cancellation,
    ) -> Result<u64, Issue> {
        let now = self.timer_read(grant, Some(watch.domain))?;
        let elapsed = now.checked_sub(watch.instant).ok_or(Issue::Unavailable)?;
        self.timer_ready(grant, cancellation)?;
        Ok(elapsed)
    }
    pub fn schedule(
        &self,
        grant: Grant,
        interval: Option<u64>,
        skip: bool,
        cancellation: &Cancellation,
    ) -> Result<Schedule, Issue> {
        let now = self.timer_read(grant, None)?;
        let interval = valid(interval.filter(|v| *v != 0))?;
        let next = valid(now.checked_add(interval))?;
        self.timer_ready(grant, cancellation)?;
        Ok(Schedule {
            domain: self.clock_domain(),
            next,
            interval,
            skip,
        })
    }
    pub fn timer_wait_for(
        &self,
        grant: Grant,
        duration: Option<u64>,
        cancellation: &Cancellation,
    ) -> Result<(), Failure> {
        let now = self.timer_read(grant, None)?;
        let target = valid(duration.and_then(|d| now.checked_add(d)))?;
        self.timer_wait_until(
            grant,
            crate::Deadline {
                domain: self.clock_domain(),
                instant: target,
            },
            cancellation,
        )
    }
    pub fn timer_wait_until(
        &self,
        grant: Grant,
        deadline: crate::Deadline,
        cancellation: &Cancellation,
    ) -> Result<(), Failure> {
        let now = self.timer_read(grant, Some(deadline.domain))?;
        valid(Some(deadline.instant))?;
        self.timer_ready(grant, cancellation)?;
        if deadline.instant <= now {
            return Ok(());
        }
        let duration = Duration::from_nanos(deadline.instant - now);
        let end = Instant::now()
            .checked_add(duration)
            .ok_or(Issue::InvalidLimit)?;
        let (guard, grace) = match self.io_work() {
            Some(p) => (p.process_guard.clone(), p.cleanup_grace),
            None => (
                crate::process_guard::ProcessGuard::local().map_err(Failure::Guard)?,
                crate::RELEASE_CLEANUP_GRACE,
            ),
        };
        let ticket = guard.reserve(grace).map_err(Failure::Guard)?;
        ticket.observe(cancellation);
        ticket.deadline(end);
        let result = (|| {
            if self.test {
                self.timer_ready(grant, cancellation)?;
                let mut clock = self.monotonic.lock().unwrap_or_else(|e| e.into_inner());
                let current = clock.as_mut().ok_or(Issue::Unavailable)?;
                *current = (*current).max(deadline.instant);
                return self.timer_ready(grant, cancellation);
            }
            loop {
                self.timer_ready(grant, cancellation)?;
                let now = self.timer_read(grant, Some(deadline.domain))?;
                if now >= deadline.instant {
                    return Ok(());
                }
                std::thread::sleep(
                    Duration::from_nanos(deadline.instant - now).min(Duration::from_millis(5)),
                );
            }
        })();
        // The host wait has settled before the runtime reacquires its scheduler lease.
        ticket.settle();
        result.map_err(Failure::Domain)
    }
    pub fn next_tick(
        &self,
        grant: Grant,
        schedule: Schedule,
        cancellation: &Cancellation,
    ) -> Result<Tick, Failure> {
        let now = self.timer_read(grant, Some(schedule.domain))?;
        valid(Some(schedule.interval).filter(|v| *v > 0))?;
        valid(Some(schedule.next))?;
        let missed = if schedule.skip && schedule.next < now {
            ((now - schedule.next) / schedule.interval)
                .checked_add(1)
                .ok_or(Issue::InvalidLimit)?
        } else {
            0
        };
        let target = valid(
            missed
                .checked_mul(schedule.interval)
                .and_then(|d| schedule.next.checked_add(d)),
        )?;
        let next = valid(target.checked_add(schedule.interval))?;
        self.timer_wait_until(
            grant,
            crate::Deadline {
                domain: schedule.domain,
                instant: target,
            },
            cancellation,
        )?;
        Ok(Tick {
            schedule: Schedule { next, ..schedule },
            missed,
        })
    }
}
