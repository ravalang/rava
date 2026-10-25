//! Extension resources (Design 61 section 7; Design 111, decision 6).
//!
//! Registered domains keep their resources in this private table. A token
//! names host, kind, slot and generation and carries no pointer; native
//! storage stays with the domain's driver inside the table. Acquisition
//! publishes a token only after the driver opened completely. Every use
//! checks host, kind, generation, owning task, state and the grant's
//! revocation. `close`, `cancel` and the host-only `release` are serialized
//! per resource, and `release` runs exactly once, after work stops; the
//! generation then advances, so stale tokens fail.
use rava_source::extensions::{Affinity, HostExtension, ResourceKind, Transfer};

/// The task that owns a resource.
pub type TaskId = u64;

/// A grant of a registered grant kind, revalidated on every use.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GrantRef {
    host: u64,
    kind: &'static str,
    slot: u32,
    generation: u64,
}

/// A resource of a registered resource kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResourceRef {
    host: u64,
    kind: &'static str,
    slot: u32,
    generation: u64,
}

impl ResourceRef {
    pub fn kind(&self) -> &'static str {
        self.kind
    }
}

/// Design 61 section 7's lifecycle states.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Opening,
    Open,
    InUse,
    Settling,
    Closed,
    Faulted,
}

/// Why the table refused a token or a request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    UnknownKind,
    WrongHost,
    WrongKind,
    Stale,
    WrongTask,
    Revoked,
    InUse,
    Settled,
    NotShareable,
    NoShareHook,
    GuardUnavailable,
}

/// What a domain knows about whether its work committed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Commitment {
    NotCommitted,
    Committed,
    Unknown,
}

/// A close that failed; the resource is `faulted`, never `closed`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CloseFailure {
    pub commitment: Commitment,
    pub reason: &'static str,
}

/// A domain's typed settlement evidence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Settlement {
    pub commitment: Commitment,
    pub detail: String,
}

/// A domain failure from opening; nothing was published.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenFailure {
    pub reason: &'static str,
}

/// The driver a domain registers for a resource kind.
pub trait ResourceDriver: Send {
    /// The domain's explicit close contract.
    fn close(&mut self) -> Result<Settlement, CloseFailure>;
    fn close_reason(&self, failure: &CloseFailure) -> crate::io::DomainValue {
        crate::io::DomainValue::Text(failure.reason.into())
    }
    /// Request interruption of the resource's work.
    fn cancel(&mut self);
    /// Free native storage. The table calls it exactly once, after work stops.
    fn release(&mut self);
    /// Captured filesystem cleanup authority of a temporary owner.
    fn temporary(&mut self) -> Option<&mut dyn crate::files::TemporaryDriver> {
        None
    }
    /// The byte operations of a reader or writer (Design 112, increment 5).
    fn bytes(&mut self) -> Option<&mut dyn crate::io::ByteDriver> {
        None
    }
    /// The resource's grant was revoked: wipe what it holds. The table calls
    /// it at revocation, or when a call that had the resource in use ends.
    fn revoke(&mut self) {}
    /// The bytes of a secret or key (Design 112, increment 7).
    fn secret(&mut self) -> Option<&mut crate::security::Material> {
        None
    }
    /// A database lease's or cursor's session, which its operations take.
    fn database(&mut self) -> Option<&mut Option<crate::database::Held>> {
        None
    }
    /// An HTTP upload, whose response `finish upload` takes.
    fn http_upload(&mut self) -> Option<&mut crate::http_client::UploadWriter> {
        None
    }
    fn http_reply(&mut self) -> Option<&mut Option<crate::http_server::Reply>> {
        None
    }
}

/// A resource taken out of the table for one call; the table marks it in
/// use until `end_use` returns it, so the call can wait without holding the
/// table.
pub struct InUse {
    token: ResourceRef,
    pub driver: Box<dyn ResourceDriver>,
}

/// An approved hook that shares an immutable resource with another task.
pub trait ShareHook {
    fn approve(&self, kind: &ResourceKind) -> bool;
}

/// A normal task exit that still owned a task-local-exclusive resource. The
/// resource was released anyway; the program's affine contract was broken.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Leak {
    pub task: TaskId,
    pub kind: &'static str,
}

struct GrantSlot {
    kind: &'static str,
    generation: u64,
    revoked: bool,
    active: Vec<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

struct Slot {
    kind: &'static ResourceKind,
    generation: u64,
    owner: TaskId,
    sharers: Vec<TaskId>,
    state: State,
    grant: GrantRef,
    charged_bytes: u64,
    driver: Option<Box<dyn ResourceDriver>>,
    reservation: Option<std::sync::Weak<std::sync::atomic::AtomicBool>>,
}

pub struct ExtensionResources {
    host: u64,
    extensions: &'static [HostExtension],
    grants: Vec<GrantSlot>,
    /// Grant slots given back by `retire_grant`, reused with their next generation.
    free_grants: Vec<u32>,
    slots: Vec<Option<Slot>>,
    generations: Vec<u64>,
    directions: Vec<(TaskId, std::sync::Weak<std::sync::atomic::AtomicUsize>)>,
}

impl std::fmt::Debug for ExtensionResources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtensionResources")
            .field("host", &self.host)
            .field("live", &self.live())
            .finish()
    }
}

pub(crate) struct DirectionPermit(std::sync::Arc<std::sync::atomic::AtomicUsize>);
impl Drop for DirectionPermit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}
/// Keeps an admitted opening slot exclusive while host acquisition runs outside
/// the table lock. Dropping it abandons the slot without taking that lock.
pub(crate) struct ResourceReservation {
    token: ResourceRef,
    alive: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl Drop for ResourceReservation {
    fn drop(&mut self) {
        self.alive
            .store(false, std::sync::atomic::Ordering::Release);
    }
}
impl Slot {
    fn abandoned(&self) -> bool {
        self.reservation.as_ref().is_some_and(|w| {
            w.upgrade()
                .is_none_or(|v| !v.load(std::sync::atomic::Ordering::Acquire))
        })
    }
}
impl ExtensionResources {
    pub fn new(host: u64, extensions: &'static [HostExtension]) -> Self {
        Self {
            host,
            extensions,
            grants: Vec::new(),
            free_grants: Vec::new(),
            slots: Vec::new(),
            generations: Vec::new(),
            directions: Default::default(),
        }
    }

    /// Count both published directions and acquisitions admitted before I/O.
    pub(crate) fn reserve_direction(
        &mut self,
        task: TaskId,
        maximum: usize,
        b: &mut crate::files::Budget<'_>,
    ) -> crate::files::Result<DirectionPermit> {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        b.visit(
            self.directions
                .len()
                .checked_add(self.slots.len())
                .ok_or(crate::files::Failure::Steps)?,
        )?;
        self.directions
            .retain(|(_, count)| count.strong_count() > 0);
        let live = self
            .slots
            .iter()
            .flatten()
            .filter(|slot| {
                slot.owner == task
                    && slot.state != State::Opening
                    && matches!(slot.kind.nominal_type, "Rava.IO.Reader" | "Rava.IO.Writer")
            })
            .count();
        let pending = match self
            .directions
            .iter()
            .find(|(owner, _)| *owner == task)
            .and_then(|(_, weak)| weak.upgrade())
        {
            Some(pending) => pending,
            None => {
                let width = std::mem::size_of::<(TaskId, std::sync::Weak<AtomicUsize>)>();
                b.hold(
                    self.directions
                        .capacity()
                        .checked_mul(width)
                        .ok_or(crate::files::Failure::Allocation)?,
                )?;
                b.hold(2 * std::mem::size_of::<usize>() + std::mem::size_of::<AtomicUsize>())?;
                let pending = Arc::new(AtomicUsize::new(0));
                b.push(&mut self.directions, (task, Arc::downgrade(&pending)))?;
                pending
            }
        };
        if live.saturating_add(pending.load(Ordering::Acquire)) >= maximum {
            return Err(crate::files::Failure::Directions);
        }
        pending.fetch_add(1, Ordering::AcqRel);
        Ok(DirectionPermit(pending))
    }
    fn resource_kind(&self, name: &str) -> Option<&'static ResourceKind> {
        self.extensions
            .iter()
            .find_map(|extension| extension.resource_kind(name))
    }

    /// A launch grant of a registered grant kind.
    pub fn issue_grant(&mut self, kind: &str) -> Result<GrantRef, Refusal> {
        let kind = self
            .extensions
            .iter()
            .find_map(|extension| extension.grant_kind(kind))
            .ok_or(Refusal::UnknownKind)?
            .nominal_type;
        let slot = match self.free_grants.pop() {
            Some(slot) => {
                let reused = &mut self.grants[slot as usize];
                reused.kind = kind;
                reused.revoked = false;
                reused.active = Vec::new();
                slot
            }
            None => {
                self.grants.push(GrantSlot {
                    kind,
                    generation: 1,
                    revoked: false,
                    active: Vec::new(),
                });
                (self.grants.len() - 1) as u32
            }
        };
        Ok(GrantRef {
            host: self.host,
            kind,
            slot,
            generation: self.grants[slot as usize].generation,
        })
    }

    /// Gives back a grant slot that no resource uses. Its next issue has a new
    /// generation, so the old reference is refused as stale. `false` while a resource uses it.
    pub(crate) fn retire_grant(&mut self, grant: GrantRef) -> bool {
        if grant.host != self.host {
            return true;
        }
        if self.slots.iter().flatten().any(|slot| slot.grant == grant) {
            return false;
        }
        if let Some(slot) = self.grants.get_mut(grant.slot as usize)
            && slot.generation == grant.generation
        {
            slot.revoked = true;
            slot.active = Vec::new();
            if let Some(next) = slot.generation.checked_add(1) {
                slot.generation = next;
                self.free_grants.push(grant.slot);
            }
        }
        true
    }

    fn slot_revoked(slot: &GrantSlot) -> bool {
        slot.revoked
            || slot
                .active
                .iter()
                .any(|flag| !flag.load(std::sync::atomic::Ordering::Acquire))
    }
    /// Attach Core's existing authority chain to this internal table grant.
    pub(crate) fn bind_active(
        &mut self,
        grant: GrantRef,
        active: Vec<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ) -> Result<(), Refusal> {
        self.check_grant(grant)?;
        self.grants[grant.slot as usize].active = active;
        Ok(())
    }
    /// Install an explicit test registration before any authority is issued,
    /// retaining the table's identity in hosts that already share it.
    pub(crate) fn register_empty(
        &mut self,
        extensions: &'static [HostExtension],
    ) -> Result<(), Refusal> {
        if !self.grants.is_empty() || self.live() != 0 {
            return Err(Refusal::InUse);
        }
        self.extensions = extensions;
        Ok(())
    }
    pub fn revoke(&mut self, grant: GrantRef) {
        if let Some(slot) = self.grants.get_mut(grant.slot as usize)
            && slot.generation == grant.generation
        {
            slot.revoked = true;
        } else {
            return;
        }
        // Resources at rest are told now; those in use when their call ends.
        for entry in self.slots.iter_mut().flatten() {
            if entry.grant == grant
                && let Some(driver) = entry.driver.as_mut()
            {
                driver.revoke();
            }
        }
    }

    fn revoked(&self, grant: GrantRef) -> bool {
        self.grants
            .get(grant.slot as usize)
            .is_some_and(|slot| slot.generation == grant.generation && Self::slot_revoked(slot))
    }

    fn check_grant(&self, grant: GrantRef) -> Result<(), Refusal> {
        if grant.host != self.host {
            return Err(Refusal::WrongHost);
        }
        let slot = self.grants.get(grant.slot as usize).ok_or(Refusal::Stale)?;
        if slot.kind != grant.kind {
            return Err(Refusal::WrongKind);
        }
        if slot.generation != grant.generation {
            return Err(Refusal::Stale);
        }
        if Self::slot_revoked(slot) {
            return Err(Refusal::Revoked);
        }
        Ok(())
    }

    fn reap_reservations(&mut self) {
        for entry in &mut self.slots {
            if entry.as_ref().is_some_and(Slot::abandoned) {
                *entry = None;
            }
        }
    }
    fn metadata_bytes(&self) -> usize {
        self.slots.capacity() * std::mem::size_of::<Option<Slot>>()
            + self.generations.capacity() * std::mem::size_of::<u64>()
    }
    /// Admit the actual shared table, including mixed-domain occupancy, before
    /// opening descriptors or changing the namespace. Capacity survives close.
    pub(crate) fn reserve_resource(
        &mut self,
        grant: GrantRef,
        kind: &str,
        task: TaskId,
        b: &mut crate::files::Budget<'_>,
    ) -> crate::files::Result<ResourceReservation> {
        use crate::files::{Failure, Issue};
        let kind = self.resource_kind(kind).ok_or(Issue::Denied)?;
        self.check_grant(grant).map_err(|_| Issue::Denied)?;
        b.visit(self.slots.len())?;
        self.reap_reservations();
        let empty = self.slots.iter().position(Option::is_none);
        let grow = empty.is_none();
        let next = |len: usize, cap: usize| -> crate::files::Result<usize> {
            if grow && len == cap {
                cap.checked_mul(2)
                    .map(|n| n.max(4))
                    .ok_or(Failure::Allocation)
            } else {
                Ok(cap)
            }
        };
        let slots = next(self.slots.len(), self.slots.capacity())?;
        let generations = next(self.generations.len(), self.generations.capacity())?;
        let planned = slots
            .checked_mul(std::mem::size_of::<Option<Slot>>())
            .and_then(|n| n.checked_add(generations.checked_mul(std::mem::size_of::<u64>())?))
            .ok_or(Failure::Allocation)?;
        // Both old arrays remain live during growth. The Arc and weak marker
        // are also acquired before any host effect.
        b.hold(
            self.metadata_bytes()
                .checked_add(planned)
                .and_then(|n| n.checked_add(64))
                .ok_or(Failure::Allocation)?,
        )?;
        b.retained_metadata = self.metadata_bytes();
        self.slots
            .try_reserve_exact(slots - self.slots.len())
            .map_err(|_| Failure::Allocation)?;
        b.retained_metadata = self.metadata_bytes();
        self.generations
            .try_reserve_exact(generations - self.generations.len())
            .map_err(|_| Failure::Allocation)?;
        b.retained_metadata = self.metadata_bytes();
        let slot = empty.unwrap_or(self.slots.len());
        if grow {
            self.slots.push(None);
            self.generations.push(0);
        }
        let generation = self.generations[slot]
            .checked_add(1)
            .ok_or(Failure::Allocation)?;
        let slot_id = u32::try_from(slot).map_err(|_| Failure::Allocation)?;
        let alive = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        self.generations[slot] = generation;
        self.slots[slot] = Some(Slot {
            kind,
            generation,
            owner: task,
            sharers: Vec::new(),
            state: State::Opening,
            grant,
            charged_bytes: 0,
            driver: None,
            reservation: Some(std::sync::Arc::downgrade(&alive)),
        });
        Ok(ResourceReservation {
            token: ResourceRef {
                host: self.host,
                kind: kind.nominal_type,
                slot: slot_id,
                generation,
            },
            alive,
        })
    }
    pub(crate) fn publish_reserved(
        &mut self,
        reserved: ResourceReservation,
        task: TaskId,
        charged_bytes: u64,
        driver: &mut Option<Box<dyn ResourceDriver>>,
    ) -> Result<ResourceRef, Refusal> {
        let token = reserved.token;
        let grant = self.entry(token, task)?.grant;
        self.check_grant(grant)?;
        let entry = self.entry(token, task)?;
        if entry.state != State::Opening || entry.abandoned() {
            return Err(Refusal::Settled);
        }
        entry.driver = driver.take();
        entry.charged_bytes = charged_bytes;
        entry.state = State::Open;
        entry.reservation = None;
        Ok(token)
    }

    /// Open a resource under `grant`. A token exists only after `open`
    /// succeeded; a failed open leaves nothing behind (N21).
    pub fn acquire(
        &mut self,
        grant: GrantRef,
        kind: &str,
        task: TaskId,
        charged_bytes: u64,
        open: impl FnOnce() -> Result<Box<dyn ResourceDriver>, OpenFailure>,
    ) -> Result<Result<ResourceRef, OpenFailure>, Refusal> {
        let kind = self.resource_kind(kind).ok_or(Refusal::UnknownKind)?;
        self.check_grant(grant)?;
        self.reap_reservations();
        let slot = match self.slots.iter().position(Option::is_none) {
            Some(slot) => slot,
            None => {
                self.slots.push(None);
                self.generations.push(0);
                self.slots.len() - 1
            }
        };
        let generation = self.generations[slot] + 1;
        self.generations[slot] = generation;
        self.slots[slot] = Some(Slot {
            kind,
            generation,
            owner: task,
            sharers: Vec::new(),
            state: State::Opening,
            grant,
            charged_bytes,
            driver: None,
            reservation: None,
        });
        match open() {
            Ok(driver) => {
                let entry = self.slots[slot].as_mut().expect("opening slot");
                entry.driver = Some(driver);
                entry.state = State::Open;
                Ok(Ok(ResourceRef {
                    host: self.host,
                    kind: kind.nominal_type,
                    slot: slot as u32,
                    generation,
                }))
            }
            Err(failure) => {
                // Partial acquisition rolls back: no token, the slot is free
                // and its generation already advanced.
                self.slots[slot] = None;
                Ok(Err(failure))
            }
        }
    }

    /// The kind of the grant a live resource was opened under, as the grant was issued
    /// (`Console`, `FileRead`, `FileWrite`); `None` for a stale or foreign token.
    pub(crate) fn resource_grant_kind(&self, token: ResourceRef) -> Option<&'static str> {
        if token.host != self.host {
            return None;
        }
        let entry = self.slots.get(token.slot as usize)?.as_ref()?;
        (entry.generation == token.generation && entry.kind.nominal_type == token.kind)
            .then_some(entry.grant.kind)
    }
    fn entry(&mut self, token: ResourceRef, task: TaskId) -> Result<&mut Slot, Refusal> {
        if token.host != self.host {
            return Err(Refusal::WrongHost);
        }
        let generation = *self
            .generations
            .get(token.slot as usize)
            .ok_or(Refusal::Stale)?;
        let entry = self.slots[token.slot as usize]
            .as_mut()
            .ok_or(Refusal::Stale)?;
        if entry.kind.nominal_type != token.kind {
            return Err(Refusal::WrongKind);
        }
        if generation != token.generation || entry.generation != token.generation {
            return Err(Refusal::Stale);
        }
        if entry.owner != task && !entry.sharers.contains(&task) {
            return Err(Refusal::WrongTask);
        }
        Ok(entry)
    }

    /// Take the resource out for one call: the token and the grant are checked
    /// first, and the entry stays in use until `end_use`.
    pub fn begin_use(&mut self, token: ResourceRef, task: TaskId) -> Result<InUse, Refusal> {
        let grant = self.entry(token, task)?.grant;
        self.check_grant(grant)?;
        let entry = self.entry(token, task)?;
        match entry.state {
            State::Open => {}
            State::InUse => return Err(Refusal::InUse),
            State::Opening | State::Settling | State::Closed | State::Faulted => {
                return Err(Refusal::Settled);
            }
        }
        entry.state = State::InUse;
        let driver = entry.driver.take().expect("open resource has its driver");
        Ok(InUse { token, driver })
    }

    /// Return a resource taken by `begin_use`.
    pub fn end_use(&mut self, used: InUse) {
        let InUse { token, mut driver } = used;
        let revoked = self.slots[token.slot as usize]
            .as_ref()
            .is_some_and(|entry| self.revoked(entry.grant));
        if revoked {
            driver.revoke();
        }
        if let Some(entry) = self.slots[token.slot as usize].as_mut()
            && entry.generation == token.generation
        {
            entry.driver = Some(driver);
            entry.state = State::Open;
        }
    }

    /// Use the resource for one call (borrow-for-call).
    pub fn borrow<T>(
        &mut self,
        token: ResourceRef,
        task: TaskId,
        body: impl FnOnce(&mut dyn ResourceDriver) -> T,
    ) -> Result<T, Refusal> {
        let grant = self.entry(token, task)?.grant;
        self.check_grant(grant)?;
        let entry = self.entry(token, task)?;
        match entry.state {
            State::Open => {}
            State::InUse => return Err(Refusal::InUse),
            State::Opening | State::Settling | State::Closed | State::Faulted => {
                return Err(Refusal::Settled);
            }
        }
        entry.state = State::InUse;
        let mut driver = entry.driver.take().expect("open resource has its driver");
        let result = body(driver.as_mut());
        let entry = self.slots[token.slot as usize]
            .as_mut()
            .expect("borrowed slot");
        entry.driver = Some(driver);
        entry.state = State::Open;
        Ok(result)
    }

    /// Begin an explicit consuming settlement, including after revocation.
    pub(crate) fn begin_settlement(
        &mut self,
        token: ResourceRef,
        task: TaskId,
    ) -> Result<InUse, Refusal> {
        let entry = self.entry(token, task)?;
        if entry.owner != task {
            return Err(Refusal::WrongTask);
        }
        match entry.state {
            State::Open => {}
            State::InUse => return Err(Refusal::InUse),
            _ => return Err(Refusal::Settled),
        }
        entry.state = State::Settling;
        Ok(InUse {
            token,
            driver: entry.driver.take().expect("open resource driver"),
        })
    }
    pub(crate) fn end_settlement(&mut self, mut used: InUse) {
        used.driver.release();
        if self
            .slots
            .get(used.token.slot as usize)
            .and_then(Option::as_ref)
            .is_some_and(|entry| entry.generation == used.token.generation)
        {
            self.slots[used.token.slot as usize] = None;
        }
    }
    /// Consume the resource with its close operation. Afterwards every copy
    /// of the token is stale. A failed close leaves typed commitment evidence
    /// and the resource `faulted`; either way the driver is released once.
    pub fn close(
        &mut self,
        token: ResourceRef,
        task: TaskId,
    ) -> Result<Result<Settlement, CloseFailure>, Refusal> {
        self.close_with_domain(token, task)
            .map(|result| result.map_err(|(failure, _)| failure))
    }
    pub(crate) fn close_with_domain(
        &mut self,
        token: ResourceRef,
        task: TaskId,
    ) -> Result<Result<Settlement, (CloseFailure, crate::io::DomainValue)>, Refusal> {
        let entry = self.entry(token, task)?;
        if entry.owner != task {
            return Err(Refusal::WrongTask);
        }
        match entry.state {
            State::Open => {}
            State::InUse => return Err(Refusal::InUse),
            State::Opening | State::Settling | State::Closed | State::Faulted => {
                return Err(Refusal::Settled);
            }
        }
        entry.state = State::Settling;
        let mut driver = entry.driver.take().expect("open resource has its driver");
        let outcome = driver.close().map_err(|failure| {
            let value = driver.close_reason(&failure);
            (failure, value)
        });
        let entry = self.slots[token.slot as usize]
            .as_mut()
            .expect("settling slot");
        entry.state = if outcome.is_ok() {
            State::Closed
        } else {
            State::Faulted
        };
        driver.release();
        self.slots[token.slot as usize] = None;
        Ok(outcome)
    }

    /// Request interruption, then release once the work has stopped. A
    /// resource already settling or settled is left as it is.
    pub fn cancel(&mut self, token: ResourceRef, task: TaskId) -> Result<(), Refusal> {
        let entry = self.entry(token, task)?;
        match entry.state {
            State::Open => {}
            State::InUse => return Err(Refusal::InUse),
            State::Opening | State::Settling | State::Closed | State::Faulted => {
                return Err(Refusal::Settled);
            }
        }
        let mut driver = entry.driver.take().expect("open resource has its driver");
        entry.state = State::Faulted;
        driver.cancel();
        driver.release();
        self.slots[token.slot as usize] = None;
        Ok(())
    }

    /// A fault while the resource is held: it is released once and becomes
    /// unusable; it never reads as closed.
    pub fn fault(&mut self, token: ResourceRef, task: TaskId) -> Result<(), Refusal> {
        let entry = self.entry(token, task)?;
        if entry.state == State::InUse {
            return Err(Refusal::InUse);
        }
        if let Some(mut driver) = entry.driver.take() {
            entry.state = State::Faulted;
            driver.release();
        }
        self.slots[token.slot as usize] = None;
        Ok(())
    }

    /// The scope-exit trigger for a finished task: every resource it owns is
    /// released. A normal exit that still owns a task-local-exclusive
    /// resource is a leak of an affine owner, which the caller reports.
    pub fn end_task(&mut self, task: TaskId, normal: bool) -> Vec<Leak> {
        let mut leaks = Vec::new();
        for slot in &mut self.slots {
            let Some(entry) = slot else { continue };
            entry.sharers.retain(|sharer| *sharer != task);
            if entry.owner != task {
                continue;
            }
            if normal
                && entry.state != State::Opening
                && entry.kind.affinity == Affinity::TaskLocalExclusive
            {
                leaks.push(Leak {
                    task,
                    kind: entry.kind.nominal_type,
                });
            }
            if let Some(mut driver) = entry.driver.take() {
                driver.cancel();
                driver.release();
            }
            *slot = None;
        }
        leaks
    }

    /// Share an immutable-shareable resource with `to` through an approved
    /// hook (N22). The shared token keeps the original grant, so revoking it
    /// stops every sharer, and the charged bytes stay with the resource.
    pub fn share(
        &mut self,
        token: ResourceRef,
        task: TaskId,
        to: TaskId,
        hook: Option<&dyn ShareHook>,
    ) -> Result<ResourceRef, Refusal> {
        let entry = self.entry(token, task)?;
        if entry.kind.affinity != Affinity::ImmutableShareable
            || entry.kind.transfer != Transfer::CheckedImmutableShare
        {
            return Err(Refusal::NotShareable);
        }
        if !hook.is_some_and(|hook| hook.approve(entry.kind)) {
            return Err(Refusal::NoShareHook);
        }
        if !entry.sharers.contains(&to) {
            entry.sharers.push(to);
        }
        Ok(token)
    }

    /// The bytes charged for a live resource.
    pub fn charged_bytes(&mut self, token: ResourceRef, task: TaskId) -> Result<u64, Refusal> {
        Ok(self.entry(token, task)?.charged_bytes)
    }

    /// Live resources; zero once every task has settled.
    pub fn live(&self) -> usize {
        self.slots
            .iter()
            .flatten()
            .filter(|slot| !slot.abandoned())
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::extensions::{
        Contract, HostOperation, ReleaseTrigger, ResourceUsage, ResourceUse,
        test_extension::{CANCELLATION, EXTENSION},
    };
    use std::sync::{Arc, Mutex};

    type Log = Arc<Mutex<Vec<&'static str>>>;

    struct TestChannel {
        log: Log,
        fail_close: bool,
    }
    impl ResourceDriver for TestChannel {
        fn close(&mut self) -> Result<Settlement, CloseFailure> {
            self.log.lock().unwrap().push("close");
            if self.fail_close {
                Err(CloseFailure {
                    commitment: Commitment::Unknown,
                    reason: "flush failed",
                })
            } else {
                Ok(Settlement {
                    commitment: Commitment::Committed,
                    detail: "closed".into(),
                })
            }
        }
        fn cancel(&mut self) {
            self.log.lock().unwrap().push("cancel");
        }
        fn release(&mut self) {
            self.log.lock().unwrap().push("release");
        }
    }

    static EXTENSIONS: &[HostExtension] = &[EXTENSION];

    fn table() -> (ExtensionResources, GrantRef, Log) {
        let mut table = ExtensionResources::new(7, EXTENSIONS);
        let grant = table.issue_grant("TestGrant").unwrap();
        (table, grant, Arc::new(Mutex::new(Vec::new())))
    }

    fn open(
        table: &mut ExtensionResources,
        grant: GrantRef,
        log: &Log,
        task: TaskId,
    ) -> ResourceRef {
        let log = log.clone();
        table
            .acquire(grant, "TestChannel", task, 64, move || {
                Ok(Box::new(TestChannel {
                    log,
                    fail_close: false,
                }))
            })
            .unwrap()
            .unwrap()
    }

    fn releases(log: &Log) -> usize {
        log.lock()
            .unwrap()
            .iter()
            .filter(|e| **e == "release")
            .count()
    }

    #[test]
    fn ending_old_settlement_preserves_a_reused_slot() {
        for fault in [false, true] {
            let (mut table, grant, log) = table();
            let token = open(&mut table, grant, &log, 1);
            let used = table.begin_settlement(token, 1).unwrap();
            if fault {
                table.fault(token, 1).unwrap();
            } else {
                table.end_task(1, false);
            }
            let replacement = open(&mut table, grant, &log, 1);
            table.end_settlement(used);
            assert_eq!(releases(&log), 1);
            assert_eq!(table.borrow(replacement, 1, |_| 42), Ok(42));
            table.close(replacement, 1).unwrap().unwrap();
            assert_eq!(releases(&log), 2);
        }
    }
    #[test]
    fn tokens_are_checked_for_host_kind_generation_task_and_revocation() {
        // N20.
        let (mut table, grant, log) = table();
        let token = open(&mut table, grant, &log, 1);
        assert_eq!(table.borrow(token, 1, |_| 42), Ok(42));
        let other_host = ResourceRef { host: 8, ..token };
        assert_eq!(table.borrow(other_host, 1, |_| ()), Err(Refusal::WrongHost));
        let other_kind = ResourceRef {
            kind: "TestGrant",
            ..token
        };
        assert_eq!(table.borrow(other_kind, 1, |_| ()), Err(Refusal::WrongKind));
        let stale = ResourceRef {
            generation: token.generation + 1,
            ..token
        };
        assert_eq!(table.borrow(stale, 1, |_| ()), Err(Refusal::Stale));
        assert_eq!(table.borrow(token, 2, |_| ()), Err(Refusal::WrongTask));
        // Unknown kinds are refused before anything opens.
        assert!(matches!(
            table.acquire(grant, "FileRead", 1, 0, || unreachable!()),
            Err(Refusal::UnknownKind)
        ));
        assert_eq!(table.issue_grant("FileRead"), Err(Refusal::UnknownKind));
        // A revoked grant stops every later use.
        table.revoke(grant);
        assert_eq!(table.borrow(token, 1, |_| ()), Err(Refusal::Revoked));
        assert!(matches!(
            table.acquire(grant, "TestChannel", 1, 0, || unreachable!()),
            Err(Refusal::Revoked)
        ));
    }

    #[test]
    fn consumption_invalidates_the_token_and_a_reused_slot_rejects_it() {
        // N20: double consume and use-after-close.
        let (mut table, grant, log) = table();
        let token = open(&mut table, grant, &log, 1);
        assert!(table.close(token, 1).unwrap().is_ok());
        assert_eq!(table.close(token, 1), Err(Refusal::Stale));
        assert_eq!(table.borrow(token, 1, |_| ()), Err(Refusal::Stale));
        let reused = open(&mut table, grant, &log, 1);
        assert_eq!(reused.slot, token.slot);
        assert_ne!(reused.generation, token.generation);
        assert_eq!(table.borrow(token, 1, |_| ()), Err(Refusal::Stale));
        assert_eq!(releases(&log), 1);
    }

    #[test]
    fn partial_acquisition_rolls_back_and_settlement_releases_exactly_once() {
        // N21.
        let (mut table, grant, log) = table();
        let failed = table
            .acquire(grant, "TestChannel", 1, 64, || {
                Err(OpenFailure {
                    reason: "device busy",
                })
            })
            .unwrap();
        assert_eq!(
            failed,
            Err(OpenFailure {
                reason: "device busy"
            })
        );
        assert_eq!(table.live(), 0);
        // Close, then cancel and fault on the same token: one release.
        let token = open(&mut table, grant, &log, 1);
        assert!(table.close(token, 1).unwrap().is_ok());
        assert_eq!(table.cancel(token, 1), Err(Refusal::Stale));
        assert_eq!(table.fault(token, 1), Err(Refusal::Stale));
        assert_eq!(releases(&log), 1);
        // Cancel first, then close: the close finds nothing to settle.
        let token = open(&mut table, grant, &log, 1);
        table.cancel(token, 1).unwrap();
        assert_eq!(table.close(token, 1), Err(Refusal::Stale));
        assert_eq!(releases(&log), 2);
        // A resource in use cannot be closed, cancelled or faulted under the call.
        let token = open(&mut table, grant, &log, 1);
        table.borrow(token, 1, |_| ()).unwrap();
        table.fault(token, 1).unwrap();
        assert_eq!(table.borrow(token, 1, |_| ()), Err(Refusal::Stale));
        assert_eq!(releases(&log), 3);
        assert_eq!(table.live(), 0);
    }

    #[test]
    fn a_failed_close_keeps_its_commitment_evidence_and_is_never_closed() {
        // N21: faulted does not mean successfully closed.
        let (mut table, grant, log) = table();
        let driver_log = log.clone();
        let token = table
            .acquire(grant, "TestChannel", 1, 64, move || {
                Ok(Box::new(TestChannel {
                    log: driver_log,
                    fail_close: true,
                }))
            })
            .unwrap()
            .unwrap();
        let failure = table.close(token, 1).unwrap().unwrap_err();
        assert_eq!(failure.commitment, Commitment::Unknown);
        assert_eq!(*log.lock().unwrap(), ["close", "release"]);
        assert_eq!(table.close(token, 1), Err(Refusal::Stale));
    }

    #[test]
    fn file_reservation_charges_mixed_table_growth_exactly_and_keeps_capacity() {
        use crate::{
            files::{Budget, Failure},
            transport::Cancellation,
        };
        let c = Cancellation::default();
        let budget = |bytes, steps| Budget {
            maximum_entries: usize::MAX,
            maximum_bytes: bytes,
            maximum_steps: steps,
            entries: 0,
            bytes: 0,
            retained_metadata: 0,
            steps: 0,
            cancellation: &c,
            active: Vec::new(),
        };
        let mixed = || {
            let mut t = ExtensionResources::new(1, rava_source::extensions::registered());
            let key_grant = t.issue_grant("Rava.Security.EntropyGrant").unwrap();
            let files = t.issue_grant("FileWrite").unwrap();
            let log = Arc::new(Mutex::new(Vec::new()));
            for _ in 0..32 {
                t.acquire(key_grant, "Rava.Security.Secret", 7, 0, || {
                    Ok(Box::new(TestChannel {
                        log: log.clone(),
                        fail_close: false,
                    }))
                })
                .unwrap()
                .unwrap();
            }
            assert_eq!(t.slots.len(), t.slots.capacity());
            (t, files, log)
        };
        let (mut probe, g, _) = mixed();
        let mut measured = budget(usize::MAX, usize::MAX);
        let reserved = probe
            .reserve_resource(g, "Rava.Files.TemporaryDirectory", 7, &mut measured)
            .unwrap();
        assert!(measured.bytes > measured.retained_metadata);
        drop(reserved);
        assert_eq!(probe.live(), 32);
        // Only the 32 published owners are leaks; the abandoned opening is not.
        assert_eq!(probe.end_task(7, true).len(), 32);
        assert_eq!(probe.live(), 0);
        for (bytes, steps, succeeds) in [
            (measured.bytes - 1, measured.steps, false),
            (measured.bytes, measured.steps - 1, false),
            (measured.bytes, measured.steps, true),
        ] {
            let (mut t, g, log) = mixed();
            let before = t.metadata_bytes();
            let mut b = budget(bytes, steps);
            let result = t.reserve_resource(g, "Rava.Files.TemporaryDirectory", 7, &mut b);
            if succeeds {
                let reservation = result.unwrap();
                let capacity = t.metadata_bytes();
                assert_eq!(capacity, b.retained_metadata);
                assert!(capacity > before);
                // A competing acquisition cannot steal the reserved opening.
                let other = t
                    .acquire(g, "Rava.Files.TemporaryDirectory", 8, 0, || {
                        Ok(Box::new(TestChannel {
                            log: log.clone(),
                            fail_close: false,
                        }))
                    })
                    .unwrap()
                    .unwrap();
                let mut driver: Option<Box<dyn ResourceDriver>> = Some(Box::new(TestChannel {
                    log,
                    fail_close: false,
                }));
                let token = t.publish_reserved(reservation, 7, 1, &mut driver).unwrap();
                assert_ne!(token.slot, other.slot);
                t.close(token, 7).unwrap().unwrap();
                t.close(other, 8).unwrap().unwrap();
                assert_eq!(t.metadata_bytes(), capacity);
            } else {
                assert!(matches!(result, Err(Failure::Allocation | Failure::Steps)));
                assert_eq!(t.metadata_bytes(), before);
            }
            assert_eq!(t.live(), 32);
            t.end_task(7, false);
            assert_eq!(t.live(), 0);
        }
    }

    #[test]
    fn a_normal_exit_that_still_owns_an_affine_resource_is_a_leak() {
        // N20: leaked normal-exit affine owner; the resource is still released.
        let (mut table, grant, log) = table();
        let _token = open(&mut table, grant, &log, 5);
        let leaks = table.end_task(5, true);
        assert_eq!(
            leaks,
            [Leak {
                task: 5,
                kind: "TestChannel"
            }]
        );
        assert_eq!(*log.lock().unwrap(), ["cancel", "release"]);
        // A cancelled or faulted task is cleaned up without a leak report.
        let _token = open(&mut table, grant, &log, 6);
        assert!(table.end_task(6, false).is_empty());
        assert_eq!(releases(&log), 2);
        assert_eq!(table.live(), 0);
    }

    struct Approve;
    impl ShareHook for Approve {
        fn approve(&self, _: &ResourceKind) -> bool {
            true
        }
    }

    #[test]
    fn only_immutable_resources_share_and_sharing_keeps_the_grant_and_charges() {
        // N22.
        let (mut table, grant, log) = table();
        let exclusive = open(&mut table, grant, &log, 1);
        assert_eq!(
            table.share(exclusive, 1, 2, Some(&Approve)),
            Err(Refusal::NotShareable)
        );
        static SHARED: &[HostExtension] = &[HostExtension {
            id: "rava.test.shared",
            resource_kinds: &[ResourceKind {
                nominal_type: "TestSnapshot",
                owner: "Rava.Test",
                affinity: Affinity::ImmutableShareable,
                close_operation: "drop snapshot",
                release_on: &[ReleaseTrigger::ExplicitClose],
                transfer: Transfer::CheckedImmutableShare,
            }],
            host_operations: &[HostOperation {
                id: "drop snapshot",
                parameters: &[("snapshot", "TestSnapshot")],
                result: "Unit",
                effects: &[],
                grant_uses: &[],
                resource_uses: &[ResourceUse {
                    parameter: 0,
                    nominal_kind: "TestSnapshot",
                    usage: ResourceUsage::Consume,
                }],
                commit_evidence: None,
                settlement_evidence: "TestSettlement",
                cancellation_contract: CANCELLATION,
            }],
            contracts: &[Contract {
                digest: CANCELLATION,
                text: "test",
            }],
            ..EXTENSION
        }];
        let mut table = ExtensionResources::new(7, SHARED);
        let grant = table.issue_grant("TestGrant").unwrap();
        let driver_log = log.clone();
        let snapshot = table
            .acquire(grant, "TestSnapshot", 1, 4096, move || {
                Ok(Box::new(TestChannel {
                    log: driver_log,
                    fail_close: false,
                }))
            })
            .unwrap()
            .unwrap();
        assert_eq!(table.share(snapshot, 1, 2, None), Err(Refusal::NoShareHook));
        let shared = table.share(snapshot, 1, 2, Some(&Approve)).unwrap();
        assert_eq!(table.borrow(shared, 2, |_| ()), Ok(()));
        assert_eq!(table.charged_bytes(shared, 2), Ok(4096));
        // Only the owner closes; revoking the original grant stops the sharer.
        assert_eq!(table.close(shared, 2), Err(Refusal::WrongTask));
        table.revoke(grant);
        assert_eq!(table.borrow(shared, 2, |_| ()), Err(Refusal::Revoked));
    }
}

#[cfg(test)]
mod direction_admission_tests {
    use super::*;
    fn budget(c: &crate::transport::Cancellation, bytes: usize) -> crate::files::Budget<'_> {
        crate::files::Budget {
            maximum_entries: usize::MAX,
            maximum_bytes: bytes,
            maximum_steps: usize::MAX,
            entries: 0,
            bytes: 0,
            retained_metadata: 0,
            steps: 0,
            cancellation: c,
            active: Vec::new(),
        }
    }
    #[test]
    fn pending_directions_admit_arc_and_vector_initial_and_growth_peaks() {
        let c = crate::transport::Cancellation::default();
        let width =
            std::mem::size_of::<(TaskId, std::sync::Weak<std::sync::atomic::AtomicUsize>)>();
        let arc = 3 * std::mem::size_of::<usize>();
        for exact in [false, true] {
            let mut table = ExtensionResources::new(1, rava_source::extensions::registered());
            let mut b = budget(&c, arc + 4 * width - usize::from(!exact));
            let result = table.reserve_direction(1, 8, &mut b);
            if exact {
                assert!(result.is_ok());
            } else {
                assert!(matches!(result, Err(crate::files::Failure::Allocation)));
                assert!(table.directions.is_empty());
            }
        }
        for exact in [false, true] {
            let mut table = ExtensionResources::new(1, rava_source::extensions::registered());
            let keep = (0..4)
                .map(|id| {
                    table
                        .reserve_direction(id, 8, &mut budget(&c, usize::MAX))
                        .unwrap()
                })
                .collect::<Vec<_>>();
            assert_eq!(table.directions.capacity(), 4);
            let mut b = budget(&c, arc + (4 + 8) * width - usize::from(!exact));
            let result = table.reserve_direction(5, 8, &mut b);
            if exact {
                assert!(result.is_ok());
                assert_eq!(table.directions.capacity(), 8);
            } else {
                assert!(matches!(result, Err(crate::files::Failure::Allocation)));
                assert_eq!(table.directions.len(), 4);
                assert_eq!(table.directions.capacity(), 4);
            }
            drop(keep);
        }
    }
}
