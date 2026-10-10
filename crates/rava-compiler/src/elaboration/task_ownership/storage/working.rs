//! Mutable transfer owners retain their proofs inside admitted arena slots.
use super::{shared::Session, *};
mod aggregate_plan;
pub(in crate::elaboration::task_ownership) use aggregate_plan::AggregateOrder;
mod body;
mod join_plan;
mod pruning;
mod route_plan;
pub(in crate::elaboration::task_ownership) use route_plan::{RecordRouting, RoutingHead};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::elaboration::task_ownership) struct ScratchId {
    index: usize,
    generation: usize,
}

// The enum remains inline: arena frames retain IDs, while one slot owns the
// complete admitted payload. Its large variant is part of the slot receipt.
#[allow(clippy::large_enum_variant)]
enum Owner<'a, 'm> {
    Value(Value<'a, 'm>),
    Environment(Environment<'a, 'm>),
    Store(CellStore<'a, 'm>),
    Generics(GenericFacts<'a, 'm>),
}
impl Owner<'_, '_> {
    fn kind(&self) -> u8 {
        match self {
            Self::Value(_) => 0,
            Self::Environment(_) => 1,
            Self::Store(_) => 2,
            Self::Generics(_) => 3,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EnvironmentDimensions {
    nodes: usize,
    sites: usize,
}
struct Slot<'a, 'm> {
    generation: usize,
    owner: Option<AdmittedTask<Owner<'a, 'm>>>,
    // Only strong bind mutates an Environment in place. Complete owner changes
    // clear this proof, except an independent copy of an already proved
    // Environment; a successful bind establishes or updates it atomically.
    environment_dimensions: Option<EnvironmentDimensions>,
}
pub(in crate::elaboration::task_ownership) struct TransferScratch<'a, 'm> {
    slots: Vec<Slot<'a, 'm>>,
    free: Vec<usize>,
    retained: usize,
}

fn failure(at: Span) -> Diagnostic {
    interface_concepts::reference_failure(
        "task working owner",
        "The transfer needs a live arena owner of the requested kind and generation.",
        at,
    )
}

struct Transaction<'operation, 'work> {
    base: usize,
    staged: usize,
    peak: usize,
    at: Span,
    session: &'operation mut Session<'work>,
}
type OperationWorkspace<'input, 'a, 'm> = (
    Slot<'a, 'm>,
    [ScratchId; 3],
    Option<ScratchId>,
    Option<&'input Slot<'a, 'm>>,
    [&'input Owner<'a, 'm>; 3],
    Environment<'a, 'm>,
    CellStore<'a, 'm>,
    GenericFacts<'a, 'm>,
    [usize; 8],
    Result<ScratchId, Diagnostic>,
    Result<(), Diagnostic>,
);
type CopyWorkspace<'input, 'a, 'm> = (
    Option<EnvironmentDimensions>,
    &'input Option<EnvironmentDimensions>,
    &'input EnvironmentDimensions,
    bool,
    ScratchId,
    &'input mut Slot<'a, 'm>,
);
fn workspace() -> usize {
    size_of::<Transaction<'_, '_>>()
        + size_of::<Growth<Slot<'_, '_>>>()
        + size_of::<Growth<usize>>()
        + size_of::<Placement<'_, '_>>()
        + size_of::<Session<'_>>()
        + size_of::<OperationWorkspace<'_, '_, '_>>()
}
impl<'operation, 'work> Transaction<'operation, 'work> {
    fn new(
        base: usize,
        at: Span,
        session: &'operation mut Session<'work>,
    ) -> Result<Self, Diagnostic> {
        let mut result = Self {
            base,
            staged: 0,
            peak: base,
            at,
            session,
        };
        result.reserve(workspace())?;
        result.tick(0)?;
        Ok(result)
    }
    fn reserve(&mut self, bytes: usize) -> Result<(), Diagnostic> {
        let next = self.staged.saturating_add(bytes);
        let observed = self.base.saturating_add(next);
        if observed > MAXIMUM {
            return Err(type_diagnostics::limit(
                "task summary metadata bytes",
                MAXIMUM,
                observed,
                "R058",
                self.at,
            ));
        }
        self.staged = next;
        self.peak = self.peak.max(observed);
        *self.session.peak = (*self.session.peak).max(observed);
        Ok(())
    }
    fn tick(&mut self, steps: usize) -> Result<(), Diagnostic> {
        *self.session.work = (*self.session.work).saturating_add(steps);
        if *self.session.work > MAX_WORK {
            return Err(type_diagnostics::limit(
                "task capture analysis steps",
                MAX_WORK,
                *self.session.work,
                "R058",
                self.at,
            ));
        }
        Ok(())
    }
    fn candidate<'a, 'm>(
        &mut self,
        build: impl FnOnce(&mut Budget) -> Result<Owner<'a, 'm>, Diagnostic>,
    ) -> Result<AdmittedTask<Owner<'a, 'm>>, Diagnostic> {
        let live = self.base + self.staged;
        let candidate = self.session.run(live, self.at, build)?;
        self.peak = self
            .peak
            .max(live.saturating_add(candidate.peak_metadata_bytes()));
        self.reserve(candidate.metadata_bytes())?;
        Ok(candidate)
    }
    fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, Diagnostic> {
        self.reserve(count.saturating_mul(size_of::<T>()))?;
        let mut result = Vec::new();
        result.try_reserve_exact(count).map_err(|_| {
            type_diagnostics::limit(
                "task summary metadata bytes",
                MAXIMUM,
                MAXIMUM + 1,
                "R058",
                self.at,
            )
        })?;
        self.reserve((result.capacity() - count).saturating_mul(size_of::<T>()))?;
        Ok(result)
    }
}

// Published vectors retain their original capacities until the transaction's
// candidate and complete replacement buffers have passed admission.
struct Growth<T>(Option<Vec<T>>);
struct Placement<'a, 'm> {
    id: ScratchId,
    reused: bool,
    growth: Growth<Slot<'a, 'm>>,
}
impl<T> Growth<T> {
    fn new(input: &Vec<T>, added: usize, tx: &mut Transaction<'_, '_>) -> Result<Self, Diagnostic> {
        let needed = input.len().saturating_add(added);
        if needed <= input.capacity() {
            return Ok(Self(None));
        }
        tx.tick(input.len())?;
        Ok(Self(Some(tx.vector(
            needed.max(input.capacity().saturating_mul(2)).max(4),
        )?)))
    }
    fn commit(self, target: &mut Vec<T>) -> usize {
        let Some(mut replacement) = self.0 else {
            return 0;
        };
        let added = (replacement.capacity() - target.capacity()) * size_of::<T>();
        replacement.append(target);
        *target = replacement;
        added
    }
}

trait Payload<'a, 'm>: Sized {
    fn borrow<'owner>(owner: &'owner Owner<'a, 'm>) -> Option<&'owner Self>;
    fn wrap(self) -> Owner<'a, 'm>;
    fn take(owner: Owner<'a, 'm>) -> Self;
}
impl<'a, 'm> Payload<'a, 'm> for Value<'a, 'm> {
    fn borrow<'owner>(owner: &'owner Owner<'a, 'm>) -> Option<&'owner Self> {
        if let Owner::Value(value) = owner {
            Some(value)
        } else {
            None
        }
    }
    fn wrap(self) -> Owner<'a, 'm> {
        Owner::Value(self)
    }
    fn take(owner: Owner<'a, 'm>) -> Self {
        let Owner::Value(value) = owner else {
            unreachable!("validated value owner")
        };
        value
    }
}
impl<'a, 'm> Payload<'a, 'm> for Environment<'a, 'm> {
    fn borrow<'owner>(owner: &'owner Owner<'a, 'm>) -> Option<&'owner Self> {
        if let Owner::Environment(value) = owner {
            Some(value)
        } else {
            None
        }
    }
    fn wrap(self) -> Owner<'a, 'm> {
        Owner::Environment(self)
    }
    fn take(owner: Owner<'a, 'm>) -> Self {
        let Owner::Environment(value) = owner else {
            unreachable!("validated environment owner")
        };
        value
    }
}
impl<'a, 'm> Payload<'a, 'm> for CellStore<'a, 'm> {
    fn borrow<'owner>(owner: &'owner Owner<'a, 'm>) -> Option<&'owner Self> {
        if let Owner::Store(value) = owner {
            Some(value)
        } else {
            None
        }
    }
    fn wrap(self) -> Owner<'a, 'm> {
        Owner::Store(self)
    }
    fn take(owner: Owner<'a, 'm>) -> Self {
        let Owner::Store(value) = owner else {
            unreachable!("validated store owner")
        };
        value
    }
}
impl<'a, 'm> Payload<'a, 'm> for GenericFacts<'a, 'm> {
    fn borrow<'owner>(owner: &'owner Owner<'a, 'm>) -> Option<&'owner Self> {
        if let Owner::Generics(value) = owner {
            Some(value)
        } else {
            None
        }
    }
    fn wrap(self) -> Owner<'a, 'm> {
        Owner::Generics(self)
    }
    fn take(owner: Owner<'a, 'm>) -> Self {
        let Owner::Generics(value) = owner else {
            unreachable!("validated generic owner")
        };
        value
    }
}

fn copy<'a, 'm>(owner: &Owner<'a, 'm>, budget: &mut Budget) -> Result<Owner<'a, 'm>, Diagnostic> {
    budget.tick(1)?;
    Ok(match owner {
        Owner::Value(value) => Owner::Value(copy_value(value, budget)?),
        Owner::Environment(value) => {
            Owner::Environment(build_environment(value, &Environment::new(), budget)?)
        }
        Owner::Store(value) => Owner::Store(build_store(value, &CellStore::new(), budget)?),
        Owner::Generics(value) => Owner::Generics(build_generic_facts(value, None, budget)?),
    })
}
fn join<'a, 'm>(
    left: &Owner<'a, 'm>,
    right: &Owner<'a, 'm>,
    budget: &mut Budget,
) -> Result<Owner<'a, 'm>, Diagnostic> {
    budget.tick(1)?;
    Ok(match (left, right) {
        (Owner::Value(left), Owner::Value(right)) => {
            Owner::Value(build_value(Input::Join(Some(left), right), budget)?)
        }
        (Owner::Environment(left), Owner::Environment(right)) => {
            Owner::Environment(build_environment(left, right, budget)?)
        }
        (Owner::Store(left), Owner::Store(right)) => {
            Owner::Store(build_store(left, right, budget)?)
        }
        (Owner::Generics(left), Owner::Generics(right)) => {
            Owner::Generics(build_generic_facts(left, Some(right), budget)?)
        }
        _ => return Err(failure(budget.at)),
    })
}

impl<'a, 'm> TransferScratch<'a, 'm> {
    pub(in crate::elaboration::task_ownership) fn new(
        external: usize,
        at: Span,
    ) -> Result<Self, Diagnostic> {
        let retained = size_of::<Self>();
        if external.saturating_add(retained) > MAXIMUM {
            return Err(type_diagnostics::limit(
                "task summary metadata bytes",
                MAXIMUM,
                external.saturating_add(retained),
                "R058",
                at,
            ));
        }
        Ok(Self {
            slots: Vec::new(),
            free: Vec::new(),
            retained,
        })
    }
    pub(in crate::elaboration::task_ownership) fn metadata_bytes(&self) -> usize {
        self.retained
    }
    fn transact<T>(
        &mut self,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
        operation: impl FnOnce(&mut Self, &mut Transaction<'_, '_>) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        // `external` excludes this arena and includes every other live owner.
        let mut tx = Transaction::new(external.saturating_add(self.retained), at, session)?;
        operation(self, &mut tx)
    }
    fn owner(&self, id: ScratchId, at: Span) -> Result<&AdmittedTask<Owner<'a, 'm>>, Diagnostic> {
        let slot = self.slots.get(id.index).ok_or_else(|| failure(at))?;
        if slot.generation != id.generation {
            return Err(failure(at));
        }
        slot.owner.as_ref().ok_or_else(|| failure(at))
    }
    fn read<T: Payload<'a, 'm>>(&self, id: ScratchId, at: Span) -> Result<&T, Diagnostic> {
        T::borrow(self.owner(id, at)?.value()).ok_or_else(|| failure(at))
    }
    pub(in crate::elaboration::task_ownership) fn value(
        &self,
        id: ScratchId,
        at: Span,
    ) -> Result<&Value<'a, 'm>, Diagnostic> {
        self.read(id, at)
    }
    pub(in crate::elaboration::task_ownership) fn environment(
        &self,
        id: ScratchId,
        at: Span,
    ) -> Result<&Environment<'a, 'm>, Diagnostic> {
        self.read(id, at)
    }
    pub(in crate::elaboration::task_ownership) fn store(
        &self,
        id: ScratchId,
        at: Span,
    ) -> Result<&CellStore<'a, 'm>, Diagnostic> {
        self.read(id, at)
    }
    pub(in crate::elaboration::task_ownership) fn generics(
        &self,
        id: ScratchId,
        at: Span,
    ) -> Result<&GenericFacts<'a, 'm>, Diagnostic> {
        self.read(id, at)
    }
    fn placement(&self, tx: &mut Transaction<'_, '_>) -> Result<Placement<'a, 'm>, Diagnostic> {
        tx.tick(2)?;
        let reused = self.free.last().copied();
        let (index, generation) = if let Some(index) = reused {
            tx.tick(3)?;
            let slot = self.slots.get(index).ok_or_else(|| failure(tx.at))?;
            if slot.owner.is_some() {
                return Err(failure(tx.at));
            }
            (
                index,
                slot.generation
                    .checked_add(1)
                    .ok_or_else(|| failure(tx.at))?,
            )
        } else {
            (self.slots.len(), 0)
        };
        let growth = Growth::new(&self.slots, usize::from(reused.is_none()), tx)?;
        tx.tick(1)?;
        Ok(Placement {
            id: ScratchId { index, generation },
            reused: reused.is_some(),
            growth,
        })
    }
    fn commit(
        &mut self,
        candidate: AdmittedTask<Owner<'a, 'm>>,
        placement: Placement<'a, 'm>,
    ) -> ScratchId {
        let Placement { id, reused, growth } = placement;
        let backing = candidate.backing_bytes();
        self.retained += growth.commit(&mut self.slots);
        if reused {
            self.free.pop();
            self.slots[id.index] = Slot {
                generation: id.generation,
                owner: Some(candidate),
                environment_dimensions: None,
            };
        } else {
            self.slots.push(Slot {
                generation: id.generation,
                owner: Some(candidate),
                environment_dimensions: None,
            });
        }
        self.retained += backing;
        id
    }
    fn publish(
        &mut self,
        candidate: AdmittedTask<Owner<'a, 'm>>,
        tx: &mut Transaction<'_, '_>,
    ) -> Result<ScratchId, Diagnostic> {
        let placement = self.placement(tx)?;
        Ok(self.commit(candidate, placement))
    }
    fn insert<T: Payload<'a, 'm>>(
        &mut self,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
        build: impl FnOnce(&mut Budget) -> Result<T, Diagnostic>,
    ) -> Result<ScratchId, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            let candidate = tx.candidate(|budget| build(budget).map(T::wrap))?;
            this.publish(candidate, tx)
        })
    }
    pub(in crate::elaboration::task_ownership) fn insert_value(
        &mut self,
        value: &Value<'a, 'm>,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.insert(external, at, session, |budget| copy_value(value, budget))
    }
    pub(in crate::elaboration::task_ownership) fn insert_environment(
        &mut self,
        value: &Environment<'a, 'm>,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.insert(external, at, session, |budget| {
            build_environment(value, &Environment::new(), budget)
        })
    }
    pub(in crate::elaboration::task_ownership) fn insert_store(
        &mut self,
        value: &CellStore<'a, 'm>,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.insert(external, at, session, |budget| {
            build_store(value, &CellStore::new(), budget)
        })
    }
    pub(in crate::elaboration::task_ownership) fn insert_generics(
        &mut self,
        value: &GenericFacts<'a, 'm>,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.insert(external, at, session, |budget| {
            build_generic_facts(value, None, budget)
        })
    }
    fn adopt<T: Payload<'a, 'm>>(
        &mut self,
        candidate: &mut Option<AdmittedTask<T>>,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            // The caller's baseline already contains the complete candidate.
            // Keep it untouched through every fallible stage, then move only
            // its descendants into the slot; its Option header stays caller-owned.
            tx.tick(1)?;
            if candidate.is_none() {
                return Err(failure(at));
            }
            tx.reserve(size_of::<AdmittedTask<Owner<'a, 'm>>>())?;
            let placement = this.placement(tx)?;
            let candidate = candidate.take().expect("admitted caller candidate");
            let backing = candidate.backing_bytes();
            let prior_peak = candidate.peak_metadata_bytes();
            let prior_work = candidate.work();
            let owner = AdmittedTask {
                value: T::wrap(candidate.value),
                metadata_bytes: size_of::<AdmittedTask<Owner<'a, 'm>>>() + backing,
                peak_metadata_bytes: prior_peak.max(tx.peak - external),
                work: prior_work,
            };
            Ok(this.commit(owner, placement))
        })
    }
    pub(in crate::elaboration::task_ownership) fn adopt_value(
        &mut self,
        candidate: &mut Option<AdmittedTask<Value<'a, 'm>>>,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.adopt(candidate, external, at, session)
    }
    pub(in crate::elaboration::task_ownership) fn adopt_environment(
        &mut self,
        candidate: &mut Option<AdmittedTask<Environment<'a, 'm>>>,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.adopt(candidate, external, at, session)
    }
    pub(in crate::elaboration::task_ownership) fn adopt_store(
        &mut self,
        candidate: &mut Option<AdmittedTask<CellStore<'a, 'm>>>,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.adopt(candidate, external, at, session)
    }
    pub(in crate::elaboration::task_ownership) fn adopt_generics(
        &mut self,
        candidate: &mut Option<AdmittedTask<GenericFacts<'a, 'm>>>,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.adopt(candidate, external, at, session)
    }
    pub(in crate::elaboration::task_ownership) fn copy(
        &mut self,
        id: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(size_of::<CopyWorkspace<'_, '_, '_>>())?;
            tx.tick(3)?;
            let owner = this.owner(id, at)?.value();
            // Validate the source generation before reading its proof. Charge
            // each branch before inspection, and both counts before copying.
            tx.tick(1)?;
            let dimensions = match owner {
                Owner::Environment(_) => {
                    tx.tick(2)?;
                    match &this.slots[id.index].environment_dimensions {
                        Some(dimensions) => {
                            tx.tick(2)?;
                            Some(*dimensions)
                        }
                        None => None,
                    }
                }
                _ => None,
            };
            let candidate = tx.candidate(|budget| copy(owner, budget))?;
            tx.tick(1)?;
            if dimensions.is_none() {
                return this.publish(candidate, tx);
            }
            // Admit the destination access and complete scalar publication
            // before placement or commit. The full clone retains its own
            // backing receipt; only exact logical dimensions are preserved.
            tx.tick(4)?;
            let placement = this.placement(tx)?;
            let copied = this.commit(candidate, placement);
            let slot = &mut this.slots[copied.index];
            slot.environment_dimensions = dimensions;
            Ok(copied)
        })
    }
    pub(in crate::elaboration::task_ownership) fn join(
        &mut self,
        left: ScratchId,
        right: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.tick(6)?;
            let left = this.owner(left, at)?.value();
            let right = this.owner(right, at)?.value();
            let candidate = tx.candidate(|budget| join(left, right, budget))?;
            this.publish(candidate, tx)
        })
    }
    fn replace_inner(
        &mut self,
        id: ScratchId,
        candidate: AdmittedTask<Owner<'a, 'm>>,
        tx: &mut Transaction<'_, '_>,
    ) -> Result<(), Diagnostic> {
        tx.tick(4)?;
        if self.owner(id, tx.at)?.value().kind() != candidate.value().kind() {
            return Err(failure(tx.at));
        }
        self.commit_replace(id, candidate);
        Ok(())
    }
    fn commit_replace(&mut self, id: ScratchId, candidate: AdmittedTask<Owner<'a, 'm>>) {
        let backing = candidate.backing_bytes();
        let old = self.slots[id.index]
            .owner
            .replace(candidate)
            .expect("validated live owner");
        let old_backing = old.backing_bytes();
        self.slots[id.index].environment_dimensions = None;
        drop(old);
        self.retained = self.retained - old_backing + backing;
    }
    #[cfg(test)]
    pub(in crate::elaboration::task_ownership) fn replace(
        &mut self,
        target: ScratchId,
        source: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<(), Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.tick(6)?;
            this.owner(target, at)?;
            let source = this.owner(source, at)?.value();
            let candidate = tx.candidate(|budget| copy(source, budget))?;
            this.replace_inner(target, candidate, tx)
        })
    }
    #[cfg(test)]
    pub(in crate::elaboration::task_ownership) fn replace_join(
        &mut self,
        target: ScratchId,
        left: ScratchId,
        right: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<(), Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.tick(9)?;
            this.owner(target, at)?;
            let left = this.owner(left, at)?.value();
            let right = this.owner(right, at)?.value();
            let candidate = tx.candidate(|budget| join(left, right, budget))?;
            this.replace_inner(target, candidate, tx)
        })
    }
    pub(in crate::elaboration::task_ownership) fn remove(
        &mut self,
        id: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<(), Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.tick(3)?;
            this.owner(id, at)?;
            let growth = Growth::new(&this.free, 1, tx)?;
            tx.tick(1)?;
            this.retained += growth.commit(&mut this.free);
            let old = this.slots[id.index]
                .owner
                .take()
                .expect("validated live owner");
            this.slots[id.index].environment_dimensions = None;
            let backing = old.backing_bytes();
            drop(old);
            this.retained -= backing;
            this.free.push(id.index);
            Ok(())
        })
    }
    fn take<T: Payload<'a, 'm>>(
        &mut self,
        id: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<AdmittedTask<T>, Diagnostic> {
        let before = *session.work;
        self.transact(external, at, session, |this, tx| {
            tx.tick(4)?;
            this.read::<T>(id, at)?;
            let growth = Growth::new(&this.free, 1, tx)?;
            // Descendants are already live in the retained slot. Admit the new
            // external carrier/header before moving those exact descendants.
            tx.reserve(size_of::<Result<AdmittedTask<T>, Diagnostic>>())?;
            tx.tick(1)?;
            this.retained += growth.commit(&mut this.free);
            let owner = this.slots[id.index]
                .owner
                .take()
                .expect("validated live owner");
            this.slots[id.index].environment_dimensions = None;
            let backing = owner.backing_bytes();
            let value = T::take(owner.value);
            this.retained -= backing;
            this.free.push(id.index);
            Ok(AdmittedTask {
                value,
                metadata_bytes: size_of::<AdmittedTask<T>>() + backing,
                peak_metadata_bytes: tx.peak - external,
                work: *tx.session.work - before,
            })
        })
    }
    pub(in crate::elaboration::task_ownership) fn take_value(
        &mut self,
        id: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
        self.take(id, external, at, session)
    }
    #[cfg(test)]
    pub(in crate::elaboration::task_ownership) fn take_environment(
        &mut self,
        id: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<AdmittedTask<Environment<'a, 'm>>, Diagnostic> {
        self.take(id, external, at, session)
    }
    #[cfg(test)]
    pub(in crate::elaboration::task_ownership) fn take_store(
        &mut self,
        id: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<AdmittedTask<CellStore<'a, 'm>>, Diagnostic> {
        self.take(id, external, at, session)
    }
    #[cfg(test)]
    pub(in crate::elaboration::task_ownership) fn take_generics(
        &mut self,
        id: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<AdmittedTask<GenericFacts<'a, 'm>>, Diagnostic> {
        self.take(id, external, at, session)
    }
}

#[cfg(test)]
mod tests;

mod operands;
