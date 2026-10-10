//! Scoped workers' plans, channels and ports (Design 63, sections 5 and 6;
//! Design 112, WP06 increment 4).
//!
//! A scope owns its channels: bounded FIFOs behind one mutex and condition
//! variable, charged by each message's transfer snapshot against the channel's
//! capacities and the policy's queue allowance. Each worker holds one `Ports`
//! naming the directions its plan declared. Waits release the worker's
//! execution permit, observe the scope's cancellation and their own deadline,
//! and hold a process guard ticket while they wait. Messages are opaque to the
//! host: the runtime sends its own transfer snapshots.
use crate::process_guard::{ProcessGuard, Ticket};
use crate::transport::Cancellation;
use crate::{EffectiveWait, IOWorkPolicy};
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

pub const MAX_WORKERS: usize = 256;
pub const MAX_CHANNELS: usize = 256;
pub const MAX_BINDINGS: usize = 4096;
pub const MAX_CHANNEL_NAME_BYTES: usize = 64;
/// Lifecycle events a report retains; older ones are counted as omitted.
pub const RECENT_EVENTS: usize = 256;
/// How long a wait sleeps before it observes cancellation again.
const CANCELLATION_SLICE: Duration = Duration::from_millis(20);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelPlan {
    pub name: String,
    /// Absent when the Nat does not fit the host's address size.
    pub maximum_items: Option<usize>,
    pub maximum_bytes: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkerPlan {
    pub sends: Vec<String>,
    pub receives: Vec<String>,
}

/// Design 63's PlanIssue; indexes count from zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanIssue {
    InvalidMaximum,
    TooManyWorkers,
    TooManyChannels,
    TooManyBindings,
    InvalidName(usize),
    DuplicateName(usize, usize),
    InvalidCapacity(usize),
    UnknownPort(usize, String),
    DuplicatePort(usize, String),
    UnconnectedChannel(usize),
}

/// Design 63's ChannelIssue, in its declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelIssue {
    InvalidPort,
    WrongDirection,
    Finished,
    NoReceivers,
    TooLarge,
    InvalidWait,
    WouldBlock,
    DeadlineExceeded,
    Cancelled,
}

/// Whether `name` is a channel name: 1 to 64 ASCII bytes of
/// `[A-Za-z][A-Za-z0-9_]*`.
pub fn valid_channel_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_CHANNEL_NAME_BYTES
        && bytes[0].is_ascii_alphabetic()
        && bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

/// Validate a plan in Design 63's order: the maximum and the counts, then each
/// channel (name, duplicate, capacity), then each worker (sends then receives,
/// unknown then duplicate), then each channel's connectivity. The caller reads
/// at most one element beyond each bound.
pub fn validate_plan(
    maximum: Option<usize>,
    workers: &[WorkerPlan],
    channels: &[ChannelPlan],
) -> Result<(), PlanIssue> {
    if maximum.is_none_or(|maximum| maximum == 0) {
        return Err(PlanIssue::InvalidMaximum);
    }
    if workers.len() > MAX_WORKERS {
        return Err(PlanIssue::TooManyWorkers);
    }
    if channels.len() > MAX_CHANNELS {
        return Err(PlanIssue::TooManyChannels);
    }
    let bindings = workers
        .iter()
        .map(|worker| worker.sends.len() + worker.receives.len())
        .sum::<usize>();
    if bindings > MAX_BINDINGS {
        return Err(PlanIssue::TooManyBindings);
    }
    for (index, channel) in channels.iter().enumerate() {
        if !valid_channel_name(&channel.name) {
            return Err(PlanIssue::InvalidName(index));
        }
        if let Some(first) = channels[..index]
            .iter()
            .position(|earlier| earlier.name == channel.name)
        {
            return Err(PlanIssue::DuplicateName(first, index));
        }
        if channel.maximum_items == Some(0) || channel.maximum_bytes == Some(0) {
            return Err(PlanIssue::InvalidCapacity(index));
        }
    }
    let known = |name: &str| channels.iter().any(|channel| channel.name == name);
    for (index, worker) in workers.iter().enumerate() {
        for list in [&worker.sends, &worker.receives] {
            for (position, name) in list.iter().enumerate() {
                if !known(name) {
                    return Err(PlanIssue::UnknownPort(index, name.clone()));
                }
                if list[..position].contains(name) {
                    return Err(PlanIssue::DuplicatePort(index, name.clone()));
                }
            }
        }
    }
    for (index, channel) in channels.iter().enumerate() {
        let sent = workers
            .iter()
            .any(|worker| worker.sends.contains(&channel.name));
        let received = workers
            .iter()
            .any(|worker| worker.receives.contains(&channel.name));
        if !(sent && received) {
            return Err(PlanIssue::UnconnectedChannel(index));
        }
    }
    Ok(())
}

/// The lifecycle events a report retains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Admitted,
    Settled,
    CancellationRequested,
    CancellationAcknowledged,
    Interrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub sequence: u64,
    pub worker: usize,
    pub kind: EventKind,
}

/// One channel's counts; after settlement accepted = delivered + discarded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelProgress {
    pub name: String,
    pub accepted: u64,
    pub delivered: u64,
    pub discarded: u64,
}

struct Message<M> {
    value: M,
    charge: usize,
}

struct Channel<M> {
    plan: ChannelPlan,
    queue: VecDeque<Message<M>>,
    bytes: usize,
    /// Send directions not yet finished, and receive directions not yet closed.
    open_senders: usize,
    open_receivers: usize,
    next_sequence: u64,
    accepted: u64,
    delivered: u64,
    discarded: u64,
    /// Senders waiting for room, in registration order.
    waiting: VecDeque<u64>,
}

struct State<M> {
    channels: Vec<Channel<M>>,
    queued_bytes: usize,
    events: VecDeque<Event>,
    next_event: u64,
    omitted: u64,
    permits: usize,
    next_waiter: u64,
}

/// One run's channels, events, execution permits and cancellation.
pub struct Scope<M> {
    state: Mutex<State<M>>,
    changed: Condvar,
    cancellation: Cancellation,
    guard: ProcessGuard,
    grace: Duration,
    queue_bytes: usize,
}

/// Cancellation, then an expired deadline: both end a wait before readiness
/// is examined again (Design 63 section 6).
fn stopped<M>(scope: &Scope<M>, wait: EffectiveWait) -> Option<ChannelIssue> {
    if scope.cancellation.is_cancelled() {
        return Some(ChannelIssue::Cancelled);
    }
    match wait {
        EffectiveWait::Until(at) if Instant::now() >= at => Some(ChannelIssue::DeadlineExceeded),
        _ => None,
    }
}

impl<M> Scope<M> {
    /// A scope for `workers` admitted plans over `channels`, with `maximum`
    /// execution permits, cancelled through `cancellation`.
    pub fn new(
        channels: &[ChannelPlan],
        workers: &[WorkerPlan],
        maximum: usize,
        policy: &IOWorkPolicy,
        cancellation: Cancellation,
    ) -> Arc<Self> {
        let channels = channels
            .iter()
            .map(|plan| Channel {
                open_senders: workers
                    .iter()
                    .filter(|worker| worker.sends.contains(&plan.name))
                    .count(),
                open_receivers: workers
                    .iter()
                    .filter(|worker| worker.receives.contains(&plan.name))
                    .count(),
                plan: plan.clone(),
                queue: VecDeque::new(),
                bytes: 0,
                next_sequence: 1,
                accepted: 0,
                delivered: 0,
                discarded: 0,
                waiting: VecDeque::new(),
            })
            .collect();
        Arc::new(Self {
            state: Mutex::new(State {
                channels,
                queued_bytes: 0,
                events: VecDeque::new(),
                next_event: 1,
                omitted: 0,
                permits: maximum,
                next_waiter: 0,
            }),
            changed: Condvar::new(),
            cancellation,
            guard: policy.process_guard.clone(),
            grace: policy.cleanup_grace,
            queue_bytes: policy.queue_bytes_per_scope,
        })
    }

    fn state(&self) -> MutexGuard<'_, State<M>> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn cancellation(&self) -> &Cancellation {
        &self.cancellation
    }

    /// Cancel the scope and wake every waiter.
    pub fn cancel(&self) {
        self.cancellation.cancel();
        self.changed.notify_all();
    }

    pub fn record(&self, worker: usize, kind: EventKind) {
        let mut state = self.state();
        let sequence = state.next_event;
        state.next_event += 1;
        if state.events.len() == RECENT_EVENTS {
            state.events.pop_front();
            state.omitted += 1;
        }
        state.events.push_back(Event {
            sequence,
            worker,
            kind,
        });
    }

    /// Take an execution permit before running Rava, waiting for one if
    /// `maximum` callbacks are executing. Cancellation does not stop this
    /// wait: a cancelled worker still runs to observe its cancellation.
    pub fn acquire_permit(&self) {
        let mut state = self.state();
        while state.permits == 0 {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        state.permits -= 1;
    }

    pub fn release_permit(&self) {
        self.state().permits += 1;
        self.changed.notify_all();
    }

    /// Wait on the condition variable for at most one cancellation slice,
    /// with the permit released.
    fn wait_once<'a>(
        &'a self,
        state: MutexGuard<'a, State<M>>,
        wait: EffectiveWait,
    ) -> MutexGuard<'a, State<M>> {
        let slice = match wait {
            EffectiveWait::Until(at) => at
                .saturating_duration_since(Instant::now())
                .min(CANCELLATION_SLICE),
            _ => CANCELLATION_SLICE,
        };
        self.changed
            .wait_timeout(state, slice)
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .0
    }

    /// A guard ticket for a wait that may block: its deadline, if finite,
    /// starts the cleanup interval, as cancellation does.
    fn ticket(&self, wait: EffectiveWait) -> Option<Ticket> {
        let ticket = self.guard.reserve(self.grace).ok()?;
        if let EffectiveWait::Until(at) = wait {
            ticket.deadline(at);
        }
        Some(ticket)
    }

    /// After every worker joined: discard what is still queued and report
    /// each channel's counts and the retained events.
    pub fn settle(&self) -> (Vec<ChannelProgress>, Vec<Event>, u64) {
        let mut state = self.state();
        let mut progress = Vec::with_capacity(state.channels.len());
        let mut released = 0;
        for channel in &mut state.channels {
            channel.discarded += channel.queue.len() as u64;
            released += channel.bytes;
            channel.queue.clear();
            channel.bytes = 0;
            progress.push(ChannelProgress {
                name: channel.plan.name.clone(),
                accepted: channel.accepted,
                delivered: channel.delivered,
                discarded: channel.discarded,
            });
        }
        state.queued_bytes -= released;
        let events = state.events.iter().copied().collect();
        (progress, events, state.omitted)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Send { finished: bool },
    Receive { closed: bool },
}

/// One worker's directions. Dropping a Ports that was not closed settles it as
/// the host's scope-exit finalization: every direction is finished or closed.
pub struct Ports<M> {
    scope: Arc<Scope<M>>,
    directions: Vec<(String, usize, Direction)>,
    closed: bool,
}

/// What `close` settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloseReceipt {
    pub finished_senders: u64,
    pub closed_receivers: u64,
}

/// A message removed from its channel and not yet published to the receiver.
/// Publishing counts it delivered; dropping it unpublished counts it discarded.
pub struct Delivery<M> {
    scope: Arc<Scope<M>>,
    channel: usize,
    value: Option<M>,
}

impl<M> Delivery<M> {
    pub fn value(&self) -> &M {
        self.value
            .as_ref()
            .expect("an unpublished delivery holds its value")
    }
    /// The receiver now holds the message.
    pub fn published(mut self) {
        self.value = None;
        self.scope.state().channels[self.channel].delivered += 1;
    }
}

impl<M> Drop for Delivery<M> {
    fn drop(&mut self) {
        if self.value.take().is_some() {
            self.scope.state().channels[self.channel].discarded += 1;
        }
    }
}

impl<M> Ports<M> {
    /// The Ports of `plan`'s worker in `scope`.
    pub fn new(scope: &Arc<Scope<M>>, plan: &WorkerPlan) -> Self {
        let index = |name: &String| {
            scope
                .state()
                .channels
                .iter()
                .position(|channel| &channel.plan.name == name)
                .expect("validated plan")
        };
        let mut directions = Vec::with_capacity(plan.sends.len() + plan.receives.len());
        for name in &plan.sends {
            directions.push((
                name.clone(),
                index(name),
                Direction::Send { finished: false },
            ));
        }
        for name in &plan.receives {
            directions.push((
                name.clone(),
                index(name),
                Direction::Receive { closed: false },
            ));
        }
        Self {
            scope: scope.clone(),
            directions,
            closed: false,
        }
    }

    /// The named direction of the wanted kind: InvalidPort for a name this
    /// worker does not hold, WrongDirection for the other kind only.
    fn direction(&self, name: &str, send: bool) -> Result<usize, ChannelIssue> {
        let mut held = false;
        for (index, (held_name, _, direction)) in self.directions.iter().enumerate() {
            if held_name == name {
                held = true;
                if matches!(direction, Direction::Send { .. }) == send {
                    return Ok(index);
                }
            }
        }
        Err(if held {
            ChannelIssue::WrongDirection
        } else {
            ChannelIssue::InvalidPort
        })
    }

    /// The checks that precede a message's snapshot: the named send direction,
    /// then Finished, then NoReceivers.
    pub fn check_send(&self, name: &str) -> Result<(), ChannelIssue> {
        let index = self.direction(name, true)?;
        let (_, channel, direction) = self.directions[index];
        if direction == (Direction::Send { finished: true }) {
            return Err(ChannelIssue::Finished);
        }
        if self.scope.state().channels[channel].open_receivers == 0 {
            return Err(ChannelIssue::NoReceivers);
        }
        Ok(())
    }

    /// Enqueue `value`, charged `charge` bytes. `wait` is absent when the
    /// source Wait was foreign or out of range. The execution permit is
    /// released while waiting.
    pub fn send(
        &mut self,
        name: &str,
        value: M,
        charge: usize,
        wait: Option<EffectiveWait>,
    ) -> Result<u64, ChannelIssue> {
        let index = self.direction(name, true)?;
        let (_, channel, direction) = self.directions[index];
        if direction == (Direction::Send { finished: true }) {
            return Err(ChannelIssue::Finished);
        }
        let scope = self.scope.clone();
        let mut state = scope.state();
        if state.channels[channel].open_receivers == 0 {
            return Err(ChannelIssue::NoReceivers);
        }
        if state.channels[channel]
            .plan
            .maximum_bytes
            .is_some_and(|maximum| charge > maximum)
            || charge > scope.queue_bytes
        {
            return Err(ChannelIssue::TooLarge);
        }
        let wait = wait.ok_or(ChannelIssue::InvalidWait)?;
        if let Some(issue) = stopped(&scope, wait) {
            return Err(issue);
        }
        let waiter = state.next_waiter;
        state.next_waiter += 1;
        state.channels[channel].waiting.push_back(waiter);
        let mut ticket = None;
        let mut released = false;
        let result = loop {
            let ready = {
                let current = &state.channels[channel];
                current.open_receivers == 0
                    || current.waiting.front() == Some(&waiter)
                        && current
                            .plan
                            .maximum_items
                            .is_none_or(|maximum| current.queue.len() < maximum)
                        && current
                            .plan
                            .maximum_bytes
                            .is_none_or(|maximum| current.bytes + charge <= maximum)
                        && state.queued_bytes + charge <= scope.queue_bytes
            };
            if ready {
                if state.channels[channel].open_receivers == 0 {
                    break Err(ChannelIssue::NoReceivers);
                }
                let current = &mut state.channels[channel];
                let sequence = current.next_sequence;
                current.next_sequence += 1;
                current.accepted += 1;
                current.bytes += charge;
                current.queue.push_back(Message { value, charge });
                state.queued_bytes += charge;
                break Ok(sequence);
            }
            if wait == EffectiveWait::Immediate {
                break Err(ChannelIssue::WouldBlock);
            }
            if let Some(issue) = stopped(&scope, wait) {
                break Err(issue);
            }
            if !released {
                released = true;
                state.permits += 1;
                scope.changed.notify_all();
                ticket = scope.ticket(wait);
            }
            state = scope.wait_once(state, wait);
        };
        let waiting = &mut state.channels[channel].waiting;
        if let Some(position) = waiting.iter().position(|w| *w == waiter) {
            waiting.remove(position);
        }
        drop(state);
        scope.changed.notify_all();
        if let Some(ticket) = ticket {
            ticket.settle();
        }
        if released {
            scope.acquire_permit();
        }
        result
    }

    /// Remove the earliest message: present, or absent at the end of the
    /// channel. The execution permit is released while waiting.
    pub fn receive(
        &mut self,
        name: &str,
        wait: Option<EffectiveWait>,
    ) -> Result<Option<Delivery<M>>, ChannelIssue> {
        let index = self.direction(name, false)?;
        let (_, channel, _) = self.directions[index];
        let wait = wait.ok_or(ChannelIssue::InvalidWait)?;
        let scope = self.scope.clone();
        if let Some(issue) = stopped(&scope, wait) {
            return Err(issue);
        }
        let mut state = scope.state();
        let mut ticket = None;
        let mut released = false;
        let result = loop {
            if let Some(message) = state.channels[channel].queue.pop_front() {
                let current = &mut state.channels[channel];
                current.bytes -= message.charge;
                state.queued_bytes -= message.charge;
                break Ok(Some(Delivery {
                    scope: scope.clone(),
                    channel,
                    value: Some(message.value),
                }));
            }
            if state.channels[channel].open_senders == 0 {
                break Ok(None);
            }
            if wait == EffectiveWait::Immediate {
                break Err(ChannelIssue::WouldBlock);
            }
            if let Some(issue) = stopped(&scope, wait) {
                break Err(issue);
            }
            if !released {
                released = true;
                state.permits += 1;
                scope.changed.notify_all();
                ticket = scope.ticket(wait);
            }
            state = scope.wait_once(state, wait);
        };
        drop(state);
        scope.changed.notify_all();
        if let Some(ticket) = ticket {
            ticket.settle();
        }
        if released {
            scope.acquire_permit();
        }
        result
    }

    /// Finish one send direction; finishing it again succeeds.
    pub fn finish(&mut self, name: &str) -> Result<(), ChannelIssue> {
        let index = self.direction(name, true)?;
        if self.finish_direction(index) {
            self.scope.changed.notify_all();
        }
        Ok(())
    }

    fn finish_direction(&mut self, index: usize) -> bool {
        let (_, channel, direction) = &mut self.directions[index];
        if *direction != (Direction::Send { finished: false }) {
            return false;
        }
        *direction = Direction::Send { finished: true };
        self.scope.state().channels[*channel].open_senders -= 1;
        true
    }

    fn close_direction(&mut self, index: usize) -> bool {
        let (_, channel, direction) = &mut self.directions[index];
        if *direction != (Direction::Receive { closed: false }) {
            return false;
        }
        *direction = Direction::Receive { closed: true };
        let mut state = self.scope.state();
        let current = &mut state.channels[*channel];
        current.open_receivers -= 1;
        if current.open_receivers == 0 {
            // Closing the final receiver discards what is queued.
            let released = current.bytes;
            current.discarded += current.queue.len() as u64;
            current.queue.clear();
            current.bytes = 0;
            state.queued_bytes -= released;
        }
        true
    }

    /// Finish every send direction and close every receive direction.
    pub fn close(mut self) -> CloseReceipt {
        self.settle_directions()
    }

    fn settle_directions(&mut self) -> CloseReceipt {
        self.closed = true;
        let mut receipt = CloseReceipt {
            finished_senders: 0,
            closed_receivers: 0,
        };
        for index in 0..self.directions.len() {
            if self.finish_direction(index) {
                receipt.finished_senders += 1;
            }
            if self.close_direction(index) {
                receipt.closed_receivers += 1;
            }
        }
        self.scope.changed.notify_all();
        receipt
    }
}

impl<M> Drop for Ports<M> {
    fn drop(&mut self) {
        if !self.closed {
            self.settle_directions();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RELEASE_CLEANUP_GRACE;

    fn channel(name: &str, items: usize, bytes: usize) -> ChannelPlan {
        ChannelPlan {
            name: name.into(),
            maximum_items: Some(items),
            maximum_bytes: Some(bytes),
        }
    }
    fn worker(sends: &[&str], receives: &[&str]) -> WorkerPlan {
        WorkerPlan {
            sends: sends.iter().map(|s| (*s).into()).collect(),
            receives: receives.iter().map(|s| (*s).into()).collect(),
        }
    }
    fn policy() -> IOWorkPolicy {
        IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap()
    }

    #[test]
    fn plans_are_validated_in_design_63_order() {
        let pair = [worker(&["a"], &[]), worker(&[], &["a"])];
        let channels = [channel("a", 1, 8)];
        assert_eq!(validate_plan(Some(1), &pair, &channels), Ok(()));
        assert_eq!(
            validate_plan(Some(0), &pair, &channels),
            Err(PlanIssue::InvalidMaximum)
        );
        assert_eq!(
            validate_plan(None, &pair, &channels),
            Err(PlanIssue::InvalidMaximum)
        );
        let many = vec![WorkerPlan::default(); MAX_WORKERS + 1];
        assert_eq!(
            validate_plan(Some(1), &many, &[]),
            Err(PlanIssue::TooManyWorkers)
        );
        let wide = vec![channel("a", 1, 1); MAX_CHANNELS + 1];
        assert_eq!(
            validate_plan(Some(1), &[], &wide),
            Err(PlanIssue::TooManyChannels)
        );
        let names = (0..=MAX_BINDINGS)
            .map(|i| format!("c{i}"))
            .collect::<Vec<_>>();
        let bound = WorkerPlan {
            sends: names,
            receives: vec![],
        };
        assert_eq!(
            validate_plan(Some(1), &[bound], &[]),
            Err(PlanIssue::TooManyBindings)
        );
        // Channels in order: name, duplicate, capacity; the first failure wins.
        for (channels, issue) in [
            (vec![channel("", 1, 1)], PlanIssue::InvalidName(0)),
            (vec![channel("1a", 1, 1)], PlanIssue::InvalidName(0)),
            (
                vec![channel(&"a".repeat(65), 1, 1)],
                PlanIssue::InvalidName(0),
            ),
            (
                vec![channel("a", 1, 1), channel("b", 1, 1), channel("a", 0, 1)],
                PlanIssue::DuplicateName(0, 2),
            ),
            (vec![channel("a", 0, 1)], PlanIssue::InvalidCapacity(0)),
            (vec![channel("a", 1, 0)], PlanIssue::InvalidCapacity(0)),
        ] {
            assert_eq!(validate_plan(Some(1), &pair, &channels), Err(issue));
        }
        // Workers in order: sends then receives, unknown then duplicate.
        assert_eq!(
            validate_plan(Some(1), &[worker(&["a", "a"], &["x"])], &channels),
            Err(PlanIssue::DuplicatePort(0, "a".into()))
        );
        assert_eq!(
            validate_plan(Some(1), &[worker(&["a"], &["x", "a"])], &channels),
            Err(PlanIssue::UnknownPort(0, "x".into()))
        );
        // A worker may both send and receive on one channel.
        assert_eq!(
            validate_plan(Some(1), &[worker(&["a"], &["a"])], &channels),
            Ok(())
        );
        assert_eq!(
            validate_plan(Some(1), &[worker(&["a"], &[])], &channels),
            Err(PlanIssue::UnconnectedChannel(0))
        );
        // An empty worker list needs an empty channel list.
        assert_eq!(validate_plan(Some(1), &[], &[]), Ok(()));
        assert_eq!(
            validate_plan(Some(1), &[], &channels),
            Err(PlanIssue::UnconnectedChannel(0))
        );
    }

    fn scope(
        channels: &[ChannelPlan],
        workers: &[WorkerPlan],
    ) -> (Arc<Scope<u32>>, Vec<Ports<u32>>) {
        let scope = Scope::new(channels, workers, 8, &policy(), Cancellation::default());
        let ports = workers
            .iter()
            .map(|plan| Ports::new(&scope, plan))
            .collect();
        (scope, ports)
    }

    #[test]
    fn channels_are_bounded_fifos_that_end_when_every_sender_finished() {
        let (scope, mut ports) = scope(
            &[channel("numbers", 2, 10)],
            &[worker(&["numbers"], &[]), worker(&[], &["numbers"])],
        );
        let mut receiver = ports.pop().unwrap();
        let mut sender = ports.pop().unwrap();
        let immediate = Some(EffectiveWait::Immediate);
        assert_eq!(sender.send("numbers", 1, 4, immediate), Ok(1));
        assert_eq!(sender.send("numbers", 2, 4, immediate), Ok(2));
        // Items and bytes bound the queue independently; one message must fit.
        assert_eq!(
            sender.send("numbers", 3, 1, immediate),
            Err(ChannelIssue::WouldBlock)
        );
        assert_eq!(
            sender.send("numbers", 3, 11, immediate),
            Err(ChannelIssue::TooLarge)
        );
        assert_eq!(
            sender.send("missing", 3, 1, immediate),
            Err(ChannelIssue::InvalidPort)
        );
        assert_eq!(
            receiver.send("numbers", 3, 1, immediate),
            Err(ChannelIssue::WrongDirection)
        );
        // An unusable wait is refused before the queue is examined.
        assert_eq!(
            sender.send("numbers", 3, 1, None),
            Err(ChannelIssue::InvalidWait)
        );
        let first = receiver.receive("numbers", immediate).unwrap().unwrap();
        assert_eq!(*first.value(), 1);
        first.published();
        assert_eq!(
            sender.send("numbers", 3, 6, None),
            Err(ChannelIssue::InvalidWait)
        );
        assert_eq!(sender.send("numbers", 3, 6, immediate), Ok(3));
        // A removed message dropped unpublished is discarded.
        drop(receiver.receive("numbers", immediate).unwrap().unwrap());
        sender.finish("numbers").unwrap();
        sender.finish("numbers").unwrap();
        assert_eq!(
            sender.send("numbers", 4, 1, immediate),
            Err(ChannelIssue::Finished)
        );
        let third = receiver.receive("numbers", immediate).unwrap().unwrap();
        assert_eq!(*third.value(), 3);
        third.published();
        // Drained and every sender finished: the end of the channel.
        assert!(receiver.receive("numbers", immediate).unwrap().is_none());
        assert_eq!(
            receiver.close(),
            CloseReceipt {
                finished_senders: 0,
                closed_receivers: 1
            }
        );
        assert_eq!(
            sender.close(),
            CloseReceipt {
                finished_senders: 0,
                closed_receivers: 0
            }
        );
        let (progress, _, _) = scope.settle();
        assert_eq!(
            progress,
            [ChannelProgress {
                name: "numbers".into(),
                accepted: 3,
                delivered: 2,
                discarded: 1
            }]
        );
    }

    #[test]
    fn closing_the_last_receiver_discards_and_refuses_later_sends() {
        let (scope, mut ports) = scope(
            &[channel("jobs", 4, 64)],
            &[worker(&["jobs"], &[]), worker(&[], &["jobs"])],
        );
        let receiver = ports.pop().unwrap();
        let mut sender = ports.pop().unwrap();
        let immediate = Some(EffectiveWait::Immediate);
        sender.send("jobs", 1, 1, immediate).unwrap();
        sender.send("jobs", 2, 1, immediate).unwrap();
        drop(receiver);
        assert_eq!(
            sender.send("jobs", 3, 1, immediate),
            Err(ChannelIssue::NoReceivers)
        );
        drop(sender);
        let (progress, _, _) = scope.settle();
        assert_eq!((progress[0].accepted, progress[0].discarded), (2, 2));
    }

    #[test]
    fn waits_end_by_delivery_deadline_or_cancellation() {
        let (scope, mut ports) = scope(
            &[channel("c", 1, 8)],
            &[worker(&["c"], &[]), worker(&[], &["c"])],
        );
        let mut receiver = ports.pop().unwrap();
        let mut sender = ports.pop().unwrap();
        let soon = Some(EffectiveWait::Until(
            Instant::now() + Duration::from_millis(30),
        ));
        assert_eq!(
            receiver.receive("c", soon).err(),
            Some(ChannelIssue::DeadlineExceeded)
        );
        let waiting = std::thread::spawn(move || {
            let value = receiver
                .receive("c", Some(EffectiveWait::Unbounded))
                .unwrap()
                .unwrap();
            let got = *value.value();
            value.published();
            (got, receiver)
        });
        std::thread::sleep(Duration::from_millis(30));
        sender
            .send("c", 7, 1, Some(EffectiveWait::Unbounded))
            .unwrap();
        let (got, mut receiver) = waiting.join().unwrap();
        assert_eq!(got, 7);
        // Cancellation wakes a blocked receiver and is reported as Cancelled.
        let canceller = {
            let scope = scope.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(30));
                scope.cancel();
            })
        };
        assert_eq!(
            receiver.receive("c", Some(EffectiveWait::Unbounded)).err(),
            Some(ChannelIssue::Cancelled)
        );
        canceller.join().unwrap();
        assert_eq!(
            sender.send("c", 8, 1, Some(EffectiveWait::Unbounded)),
            Err(ChannelIssue::Cancelled)
        );
    }

    #[test]
    fn events_keep_the_last_256_and_count_the_rest() {
        let (scope, _ports) = scope(&[], &[]);
        for index in 0..300 {
            scope.record(index, EventKind::Admitted);
        }
        let (_, events, omitted) = scope.settle();
        assert_eq!((events.len(), omitted), (256, 44));
        assert_eq!(events[0].sequence, 45);
        assert_eq!(events[255].sequence, 300);
    }
}
