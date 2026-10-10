//! Monotone task summaries retain exact bodies in bounded invocation contexts.
use super::*;
use std::{collections::VecDeque, mem::size_of};
use storage::{AdmittedTask, shared::Session};
mod admission;
mod contexts;
mod depth;
mod roles;
use admission::{Transaction, VectorGrowth, queue_growth};
pub(super) use contexts::TransferKey;
use contexts::{ContextKey, InvocationId};
use roles::CallRole;

const MAXIMUM: usize = crate::package::interface::admission::MAXIMUM;

#[derive(Clone, Copy, PartialEq, Eq)]
struct CallerSite {
    caller: Option<TransferKey>,
    span: Span,
    job: Option<Span>,
}
struct TransferResult<'a, 'm> {
    normal_exit: bool,
    returned: AdmittedTask<Value<'a, 'm>>,
    cells: AdmittedTask<CellStore<'a, 'm>>,
}
struct Entry<'a, 'm> {
    key: TransferKey,
    owner: usize,
    function: TaskFunction<'a, 'm>,
    incoming: AdmittedTask<Environment<'a, 'm>>,
    incoming_generics: AdmittedTask<GenericFacts<'a, 'm>>,
    incoming_cells: AdmittedTask<CellStore<'a, 'm>>,
    result: Option<TransferResult<'a, 'm>>,
    callers: Vec<TransferKey>,
    callees: Vec<TransferKey>,
    sites: Vec<CallerSite>,
    repeated: bool,
    queued: bool,
}
impl Entry<'_, '_> {
    fn backing(&self) -> usize {
        self.incoming.backing_bytes()
            + self.incoming_generics.backing_bytes()
            + self.incoming_cells.backing_bytes()
            + self
                .result
                .as_ref()
                .map_or(0, |r| r.returned.backing_bytes() + r.cells.backing_bytes())
            + (self.callers.capacity() + self.callees.capacity()) * size_of::<TransferKey>()
            + self.sites.capacity() * size_of::<CallerSite>()
    }
}
pub(super) struct TaskWorklist<'a, 'm> {
    entries: Vec<Entry<'a, 'm>>,
    index: BTreeMap<TransferKey, usize>,
    owners: BTreeMap<FunctionKey, usize>,
    role_indexes: Vec<Option<roles::RoleIndex<'a>>>,
    contexts: Vec<ContextKey>,
    context_index: BTreeMap<ContextKey, InvocationId>,
    queue: VecDeque<usize>,
    baseline: usize,
    retained: usize,
    peak: usize,
    work: usize,
}
pub(super) struct EntryView<'view, 'a, 'm> {
    entry: &'view Entry<'a, 'm>,
}
impl<'view, 'a, 'm> EntryView<'view, 'a, 'm> {
    pub(super) fn function(&self) -> TaskFunction<'a, 'm> {
        self.entry.function
    }
    #[cfg(test)]
    pub(super) fn incoming(&self) -> &'view Environment<'a, 'm> {
        self.entry.incoming.value()
    }
    #[cfg(test)]
    pub(super) fn incoming_cells(&self) -> &'view CellStore<'a, 'm> {
        self.entry.incoming_cells.value()
    }
    #[cfg(test)]
    pub(super) fn incoming_generics(&self) -> &'view GenericFacts<'a, 'm> {
        self.entry.incoming_generics.value()
    }
    pub(super) fn repeated(&self) -> bool {
        self.entry.repeated
    }
    #[cfg(test)]
    pub(super) fn key(&self) -> TransferKey {
        self.entry.key
    }
    #[cfg(test)]
    pub(super) fn sites(&self) -> impl Iterator<Item = (Option<TransferKey>, Span)> + 'view {
        self.entry.sites.iter().map(|site| (site.caller, site.span))
    }
    pub(super) fn published(&self) -> bool {
        self.entry.result.is_some()
    }
    #[cfg(test)]
    pub(super) fn result(&self) -> Option<ResultView<'view, 'a, 'm>> {
        self.entry.result.as_ref().map(|result| ResultView {
            normal_exit: result.normal_exit,
            returned: result.returned.value(),
            cells: result.cells.value(),
        })
    }
}
#[cfg(test)]
#[derive(Clone, Copy)]
pub(super) struct ResultView<'view, 'a, 'm> {
    pub(super) normal_exit: bool,
    pub(super) returned: &'view Value<'a, 'm>,
    pub(super) cells: &'view CellStore<'a, 'm>,
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum CallPartition {
    Direct,
    TaskItem(usize),
    TaskFolded,
}
#[derive(Clone, Copy)]
pub(super) struct CallSite {
    key: TransferKey,
    role: CallRole,
    partition: CallPartition,
    job: Option<Span>,
}
impl CallSite {
    pub(super) fn span(self) -> Span {
        self.role.span
    }
}
fn failure(at: Span) -> Diagnostic {
    interface_concepts::reference_failure(
        "task worklist",
        "The task analysis needs a previously requested checked function.",
        at,
    )
}
impl<'a, 'm> TaskWorklist<'a, 'm> {
    pub(super) fn new(baseline: usize, at: Span) -> Result<Self, Diagnostic> {
        let retained = size_of::<Self>();
        if baseline.saturating_add(retained) > MAXIMUM {
            return Err(type_diagnostics::limit(
                "task summary metadata bytes",
                MAXIMUM,
                baseline.saturating_add(retained),
                "R058",
                at,
            ));
        }
        Ok(Self {
            entries: Vec::new(),
            index: BTreeMap::new(),
            owners: BTreeMap::new(),
            role_indexes: Vec::new(),
            contexts: Vec::new(),
            context_index: BTreeMap::new(),
            queue: VecDeque::new(),
            baseline,
            retained,
            peak: baseline + retained,
            work: 0,
        })
    }
    pub(super) fn metadata_bytes(&self) -> usize {
        self.retained
    }
    pub(super) fn peak_metadata_bytes(&self) -> usize {
        self.peak
    }
    pub(super) fn work(&self) -> usize {
        self.work
    }
    pub(super) fn storage_session(&mut self) -> Session<'_> {
        Session {
            work: &mut self.work,
            peak: &mut self.peak,
        }
    }
    /// Discovery keys and borrowed views share the consuming adapter's charged
    /// inspection boundary. They retain no references into mutable entry owners.
    #[cfg(test)]
    pub(super) fn discovery_keys(&self) -> impl Iterator<Item = TransferKey> + '_ {
        self.entries.iter().map(|entry| entry.key)
    }
    pub(super) fn view(&self, key: TransferKey) -> Option<EntryView<'_, 'a, 'm>> {
        self.index.get(&key).map(|&index| EntryView {
            entry: &self.entries[index],
        })
    }
    fn transact<T>(
        &mut self,
        scratch: usize,
        at: Span,
        operation: impl FnOnce(&mut Self, &mut Transaction) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        let mut tx = Transaction::new(
            self.baseline
                .saturating_add(self.retained)
                .saturating_add(scratch),
            self.work,
            at,
        )?;
        let result = operation(self, &mut tx);
        self.work = tx.work;
        self.peak = self.peak.max(tx.peak);
        result
    }
    pub(super) fn charge_transfer(
        &mut self,
        amount: usize,
        scratch: usize,
        at: Span,
    ) -> Result<(), Diagnostic> {
        self.transact(scratch, at, |_, tx| tx.tick(amount))
    }
    pub(super) fn next(
        &mut self,
        scratch: usize,
        at: Span,
    ) -> Result<Option<TransferKey>, Diagnostic> {
        self.transact(scratch, at, |this, tx| {
            tx.tick(1)?;
            Ok(this.queue.pop_front().map(|index| {
                this.entries[index].queued = false;
                this.entries[index].key
            }))
        })
    }
    pub(super) fn call_site(
        &mut self,
        caller: TransferKey,
        expression: &Expr,
        scratch: usize,
    ) -> Result<CallSite, Diagnostic> {
        self.transact(scratch, expression.span, |this, tx| {
            tx.lookup(this.index.len())?;
            let index = *this.index.get(&caller).ok_or_else(|| failure(tx.at))?;
            tx.tick(2)?;
            let entry = &this.entries[index];
            let function = entry.function;
            let owner = entry.owner;
            let role =
                if let Some(cache) = this.role_indexes.get(owner).ok_or_else(|| failure(tx.at))? {
                    cache.find(function.key(), expression, tx)?
                } else {
                    // Borrow the exact already requested checked body. No body or
                    // caller authority is reconstructed from the shared context.
                    let cache = roles::build(function, tx)?;
                    let role = cache.find(function.key(), expression, tx)?;
                    tx.tick(1)?;
                    let backing = cache.backing();
                    this.role_indexes[owner] = Some(cache);
                    tx.release(size_of::<roles::RoleIndex<'_>>());
                    this.retained += backing;
                    role
                };
            Ok(CallSite {
                key: caller,
                role,
                partition: CallPartition::Direct,
                job: None,
            })
        })
    }
    pub(super) fn callback_site(
        &mut self,
        site: CallSite,
        jobs: &Expr,
        position: Option<usize>,
        scratch: usize,
    ) -> Result<CallSite, Diagnostic> {
        self.transact(scratch, site.role.span, |this, tx| {
            tx.lookup(this.index.len())?;
            if !this.index.contains_key(&site.key) || site.role.owner != site.key.function {
                return Err(failure(tx.at));
            }
            tx.tick(3)?;
            let (partition, job) = if let Some(position) = position {
                let Kind::List(items) = &jobs.kind else {
                    return Err(failure(tx.at));
                };
                let job = items.get(position).ok_or_else(|| failure(tx.at))?;
                (CallPartition::TaskItem(position), job.span)
            } else {
                (CallPartition::TaskFolded, jobs.span)
            };
            Ok(CallSite {
                partition,
                job: Some(job),
                ..site
            })
        })
    }
    pub(super) fn discovery_key(&self, ordinal: usize) -> Option<TransferKey> {
        self.entries.get(ordinal).map(|entry| entry.key)
    }
    pub(super) fn settled(&self) -> bool {
        self.queue.is_empty()
    }
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn request(
        &mut self,
        function: TaskFunction<'a, 'm>,
        incoming: &Environment<'a, 'm>,
        cells: &CellStore<'a, 'm>,
        caller: Option<CallSite>,
        at: Span,
        repeated: bool,
        scratch: usize,
    ) -> Result<TransferKey, Diagnostic> {
        self.request_with_generics(
            function,
            incoming,
            &Vec::new(),
            cells,
            caller,
            at,
            repeated,
            scratch,
        )
    }
    // Exact borrowed input owners and call authority remain separate arguments;
    // one wrapper contains the transaction instead of introducing copied inputs.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn request_with_generics(
        &mut self,
        function: TaskFunction<'a, 'm>,
        incoming: &Environment<'a, 'm>,
        generics: &GenericFacts<'a, 'm>,
        cells: &CellStore<'a, 'm>,
        caller: Option<CallSite>,
        at: Span,
        repeated: bool,
        scratch: usize,
    ) -> Result<TransferKey, Diagnostic> {
        self.transact(scratch, at, |this, tx| {
            this.request_inner(function, incoming, generics, cells, caller, repeated, tx)
        })
    }
    #[allow(clippy::too_many_arguments)] // Keep the exact immutable owners borrowed through admission.
    fn request_inner(
        &mut self,
        function: TaskFunction<'a, 'm>,
        incoming: &Environment<'a, 'm>,
        generics: &GenericFacts<'a, 'm>,
        cells: &CellStore<'a, 'm>,
        caller: Option<CallSite>,
        repeated: bool,
        tx: &mut Transaction,
    ) -> Result<TransferKey, Diagnostic> {
        tx.tick(3)?;
        if generics.len() != function.body().signature.rigids.len() {
            return Err(interface_concepts::reference_failure(
                "task generic input",
                "Every checked generic ordinal needs one complete structural fact.",
                tx.at,
            ));
        }
        let caller_index = if let Some(caller) = caller {
            tx.lookup(self.index.len())?;
            let index = *self.index.get(&caller.key).ok_or_else(|| failure(tx.at))?;
            if caller.role.owner != caller.key.function || caller.role.span != tx.at {
                return Err(failure(tx.at));
            }
            Some(index)
        } else {
            None
        };
        let context = self.choose_context(function.key(), caller, tx)?;
        let key = TransferKey {
            function: function.key(),
            invocation: context.invocation,
        };
        tx.lookup(self.index.len())?;
        let previous = self.index.get(&key).copied();
        if previous.is_none() && self.entries.len() >= MAX_MATERIALIZED_TYPE_NODES {
            return Err(type_diagnostics::limit(
                "task capture nodes",
                MAX_MATERIALIZED_TYPE_NODES,
                self.entries.len().saturating_add(1),
                "R058",
                tx.at,
            ));
        }
        tx.lookup(self.owners.len())?;
        let known_owner = self.owners.get(&key.function).copied();
        let owner = known_owner.unwrap_or(self.owners.len());
        let old = previous.map(|i| &self.entries[i]);
        let mut new_caller = caller.is_some();
        if let (Some(old), Some(caller)) = (old, caller) {
            for value in &old.callers {
                tx.tick(1)?;
                if *value == caller.key {
                    new_caller = false;
                    break;
                }
            }
        }
        let call_site = CallerSite {
            caller: caller.map(|site| site.key),
            span: caller.map_or(tx.at, |site| site.role.span),
            job: caller.and_then(|site| site.job),
        };
        let mut new_site = true;
        if let Some(old) = old {
            for value in &old.sites {
                tx.tick(1)?;
                if *value == call_site {
                    new_site = false;
                    break;
                }
            }
        }
        let cycle = if new_caller {
            self.validate_edge(previous, owner, caller_index.expect("known caller"), tx)?
        } else {
            false
        };
        let repeated = repeated
            || cycle
            || context.folded
            || old.is_some_and(|entry| entry.repeated)
            || caller_index.is_some_and(|i| self.entries[i].repeated);
        let env = tx.join_environment(
            old.map_or(&Environment::new(), |entry| entry.incoming.value()),
            incoming,
        )?;
        let state = tx.join_store(
            old.map_or(&CellStore::new(), |entry| entry.incoming_cells.value()),
            cells,
        )?;
        let generic = match old {
            Some(old) => tx.join_generic_facts(old.incoming_generics.value(), generics)?,
            None => tx.copy_generic_facts(generics)?,
        };
        let changed = match old {
            Some(old) => {
                !tx.equal_environment(old.incoming.value(), env.value())?
                    || !tx.equal_store(old.incoming_cells.value(), state.value())?
                    || !tx.equal_generic_facts(old.incoming_generics.value(), generic.value())?
            }
            None => true,
        };
        let target = previous.unwrap_or(self.entries.len());
        let repeated_entries = if repeated {
            self.repeated_descendants(target, &context, caller, tx)?
        } else {
            tx.indices(0)?
        };
        let enqueue_target = (changed || old.is_none_or(|entry| repeated != entry.repeated))
            && old.is_none_or(|entry| !entry.queued);
        let mut queue_count = usize::from(enqueue_target);
        for &index in &repeated_entries {
            tx.tick(1)?;
            if index != target && !self.entries[index].repeated && !self.entries[index].queued {
                queue_count += 1;
            }
        }
        let entry_growth = VectorGrowth::new(
            self.entries.len(),
            self.entries.capacity(),
            usize::from(previous.is_none()),
            tx,
        )?;
        let context_growth = VectorGrowth::new(
            self.contexts.len(),
            self.contexts.capacity(),
            usize::from(context.fresh),
            tx,
        )?;
        let role_growth = VectorGrowth::new(
            self.role_indexes.len(),
            self.role_indexes.capacity(),
            usize::from(known_owner.is_none()),
            tx,
        )?;
        let caller_growth = VectorGrowth::new(
            old.map_or(0, |entry| entry.callers.len()),
            old.map_or(0, |entry| entry.callers.capacity()),
            usize::from(new_caller),
            tx,
        )?;
        let callee_growth = VectorGrowth::new(
            caller_index.map_or(0, |i| self.entries[i].callees.len()),
            caller_index.map_or(0, |i| self.entries[i].callees.capacity()),
            usize::from(new_caller),
            tx,
        )?;
        let site_growth = VectorGrowth::new(
            old.map_or(0, |entry| entry.sites.len()),
            old.map_or(0, |entry| entry.sites.capacity()),
            usize::from(new_site),
            tx,
        )?;
        let queue_growth = queue_growth(&self.queue, queue_count, tx)?;
        let index_bytes = storage::tree_bytes::<TransferKey, usize>(
            self.entries.len() + usize::from(previous.is_none()),
        ) - storage::tree_bytes::<TransferKey, usize>(self.entries.len());
        let context_bytes =
            storage::tree_bytes::<ContextKey, InvocationId>(
                self.contexts.len() + usize::from(context.fresh),
            ) - storage::tree_bytes::<ContextKey, InvocationId>(self.contexts.len());
        let owner_bytes = storage::tree_bytes::<FunctionKey, usize>(
            self.owners.len() + usize::from(known_owner.is_none()),
        ) - storage::tree_bytes::<FunctionKey, usize>(self.owners.len());
        tx.reserve(index_bytes + context_bytes + owner_bytes)?;
        if previous.is_none() {
            tx.lookup(self.index.len())?;
        }
        if context.fresh {
            tx.lookup(self.context_index.len())?;
        }
        if known_owner.is_none() {
            tx.lookup(self.owners.len())?;
        }
        // Context, input, provenance, dependency and queue admission is one
        // transaction. Nothing below allocates outside the admitted growth plans.
        self.retained += entry_growth.commit(&mut self.entries);
        self.retained += context_growth.commit(&mut self.contexts);
        self.retained += role_growth.commit(&mut self.role_indexes);
        self.retained += admission::commit_queue(queue_growth, &mut self.queue);
        if context.fresh {
            self.contexts.push(context.key);
            self.context_index.insert(context.key, context.invocation);
            self.retained += context_bytes;
        }
        if known_owner.is_none() {
            self.owners.insert(key.function, owner);
            self.role_indexes.push(None);
            self.retained += owner_bytes;
        }
        let index = if let Some(index) = previous {
            let entry = &mut self.entries[index];
            let before = entry.backing();
            if changed {
                entry.incoming = env;
                entry.incoming_cells = state;
                entry.incoming_generics = generic;
            }
            caller_growth.commit(&mut entry.callers);
            site_growth.commit(&mut entry.sites);
            if new_caller {
                entry.callers.push(caller.expect("registered caller").key);
            }
            if new_site {
                entry.sites.push(call_site);
            }
            self.retained = self.retained - before + entry.backing();
            index
        } else {
            let mut entry = Entry {
                key,
                owner,
                function,
                incoming: env,
                incoming_generics: generic,
                incoming_cells: state,
                result: None,
                callers: Vec::new(),
                callees: Vec::new(),
                sites: Vec::new(),
                repeated: false,
                queued: false,
            };
            caller_growth.commit(&mut entry.callers);
            site_growth.commit(&mut entry.sites);
            if new_caller {
                entry.callers.push(caller.expect("registered caller").key);
            }
            if new_site {
                entry.sites.push(call_site);
            }
            self.retained += entry.backing() + index_bytes;
            let index = self.entries.len();
            self.entries.push(entry);
            self.index.insert(key, index);
            index
        };
        if new_caller {
            let entry = &mut self.entries[caller_index.expect("known caller")];
            let before = entry.backing();
            callee_growth.commit(&mut entry.callees);
            entry.callees.push(key);
            self.retained = self.retained - before + entry.backing();
        }
        if enqueue_target {
            self.entries[index].queued = true;
            self.queue.push_back(index);
        }
        self.entries[index].repeated = repeated;
        for &index in &repeated_entries {
            let entry = &mut self.entries[index];
            if !entry.repeated && !entry.queued {
                entry.queued = true;
                self.queue.push_back(index);
            }
            entry.repeated = true;
        }
        Ok(key)
    }
    pub(super) fn declaration_context(
        &mut self,
        key: TransferKey,
        scratch: usize,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        self.transact(scratch, at, |this, tx| {
            tx.lookup(this.index.len())?;
            if !this.index.contains_key(&key) {
                return Err(failure(at));
            }
            let mut invocation = key.invocation;
            loop {
                tx.tick(2)?;
                match *this.contexts.get(invocation.0).ok_or_else(|| failure(at))? {
                    ContextKey::Root(function) => {
                        tx.lookup(this.index.len())?;
                        let root = TransferKey {
                            function,
                            invocation,
                        };
                        let index = *this.index.get(&root).ok_or_else(|| failure(at))?;
                        tx.tick(2)?;
                        return Ok(!this.entries[index]
                            .function
                            .body()
                            .signature
                            .rigids
                            .is_empty());
                    }
                    ContextKey::Call { parent, .. } => invocation = parent,
                }
            }
        })
    }
    pub(super) fn copy_incoming(
        &mut self,
        key: TransferKey,
        scratch: usize,
        at: Span,
    ) -> Result<AdmittedTask<Environment<'a, 'm>>, Diagnostic> {
        self.transact(scratch, at, |this, tx| {
            tx.lookup(this.index.len())?;
            let index = *this.index.get(&key).ok_or_else(|| failure(at))?;
            tx.tick(2)?;
            tx.join_environment(&Environment::new(), this.entries[index].incoming.value())
        })
    }
    pub(super) fn copy_incoming_generics(
        &mut self,
        key: TransferKey,
        scratch: usize,
        at: Span,
    ) -> Result<AdmittedTask<GenericFacts<'a, 'm>>, Diagnostic> {
        self.transact(scratch, at, |this, tx| {
            tx.lookup(this.index.len())?;
            let index = *this.index.get(&key).ok_or_else(|| failure(at))?;
            tx.tick(2)?;
            tx.copy_generic_facts(this.entries[index].incoming_generics.value())
        })
    }
    pub(super) fn copy_incoming_cells(
        &mut self,
        key: TransferKey,
        scratch: usize,
        at: Span,
    ) -> Result<AdmittedTask<CellStore<'a, 'm>>, Diagnostic> {
        self.transact(scratch, at, |this, tx| {
            tx.lookup(this.index.len())?;
            let index = *this.index.get(&key).ok_or_else(|| failure(at))?;
            tx.tick(2)?;
            tx.join_store(
                &CellStore::new(),
                this.entries[index].incoming_cells.value(),
            )
        })
    }
    pub(super) fn copy_returned(
        &mut self,
        key: TransferKey,
        scratch: usize,
        at: Span,
    ) -> Result<Option<AdmittedTask<Value<'a, 'm>>>, Diagnostic> {
        self.transact(scratch, at, |this, tx| {
            tx.lookup(this.index.len())?;
            let index = *this.index.get(&key).ok_or_else(|| failure(at))?;
            tx.tick(2)?;
            let Some(result) = this.entries[index]
                .result
                .as_ref()
                .filter(|result| result.normal_exit)
            else {
                return Ok(None);
            };
            Ok(Some(tx.copy_value(result.returned.value())?))
        })
    }
    pub(super) fn copy_outgoing_cells(
        &mut self,
        key: TransferKey,
        scratch: usize,
        at: Span,
    ) -> Result<Option<AdmittedTask<CellStore<'a, 'm>>>, Diagnostic> {
        self.transact(scratch, at, |this, tx| {
            tx.lookup(this.index.len())?;
            let index = *this.index.get(&key).ok_or_else(|| failure(at))?;
            tx.tick(2)?;
            let Some(result) = this.entries[index]
                .result
                .as_ref()
                .filter(|result| result.normal_exit)
            else {
                return Ok(None);
            };
            Ok(Some(
                tx.join_store(&CellStore::new(), result.cells.value())?,
            ))
        })
    }
    pub(super) fn publish(
        &mut self,
        key: TransferKey,
        normal_exit: bool,
        returned: &Value<'a, 'm>,
        cells: &CellStore<'a, 'm>,
        scratch: usize,
        at: Span,
    ) -> Result<(), Diagnostic> {
        self.transact(scratch, at, |this, tx| {
            tx.lookup(this.index.len())?;
            let index = *this.index.get(&key).ok_or_else(|| failure(at))?;
            let entry = &this.entries[index];
            let old = entry.result.as_ref();
            if !normal_exit && (!returned.empty() || !cells.is_empty()) {
                return Err(interface_concepts::reference_failure(
                    "task normal exit",
                    "A nonreturning task summary carries empty returned and outgoing Cell owners.",
                    at,
                ));
            }
            if old.is_some_and(|result| result.normal_exit) && !normal_exit {
                return Ok(());
            }
            let next_normal_exit = normal_exit || old.is_some_and(|result| result.normal_exit);
            let value = tx.join_value(
                old.map_or(&Value::default(), |r| r.returned.value()),
                returned,
            )?;
            let state = tx.join_store(old.map_or(&CellStore::new(), |r| r.cells.value()), cells)?;
            let changed = match old {
                Some(old) => {
                    next_normal_exit != old.normal_exit
                        || !tx.equal_value(old.returned.value(), value.value())?
                        || !tx.equal_store(old.cells.value(), state.value())?
                }
                None => true,
            };
            if !changed {
                return Ok(());
            }
            let mut count = 0;
            for key in &entry.callers {
                tx.lookup(this.index.len())?;
                // Admit the second lookup used while committing the queue too.
                tx.lookup(this.index.len())?;
                // Both borrowed site scans are admitted before publication.
                // Callback results and Cell stores stay in their worker; only
                // an ordinary call consumes the callee's returned summary.
                tx.tick(entry.sites.len().saturating_mul(12).saturating_add(4))?;
                let ordinary = entry
                    .sites
                    .iter()
                    .any(|site| site.caller == Some(*key) && site.job.is_none());
                if ordinary && !this.entries[this.index[key]].queued {
                    count += 1;
                }
            }
            let growth = queue_growth(&this.queue, count, tx)?;
            let before = entry.backing();
            this.retained += admission::commit_queue(growth, &mut this.queue);
            let entry = &mut this.entries[index];
            entry.result = Some(TransferResult {
                normal_exit: next_normal_exit,
                returned: value,
                cells: state,
            });
            this.retained = this.retained - before + entry.backing();
            for position in 0..this.entries[index].callers.len() {
                let key = this.entries[index].callers[position];
                let ordinary = this.entries[index]
                    .sites
                    .iter()
                    .any(|site| site.caller == Some(key) && site.job.is_none());
                let caller = this.index[&key];
                // The queue addition was admitted above for every unqueued caller.
                if ordinary && !this.entries[caller].queued {
                    this.entries[caller].queued = true;
                    this.queue.push_back(caller);
                }
            }
            Ok(())
        })
    }
    fn validate_edge(
        &self,
        target: Option<usize>,
        target_owner: usize,
        caller: usize,
        tx: &mut Transaction,
    ) -> Result<bool, Diagnostic> {
        if depth::try_acyclic(self, target, target_owner, caller, tx)? {
            return Ok(false);
        }
        self.validate_edge_paths(target, target_owner, caller, tx)
    }
    fn validate_edge_paths(
        &self,
        target: Option<usize>,
        target_owner: usize,
        caller: usize,
        tx: &mut Transaction,
    ) -> Result<bool, Diagnostic> {
        let count = self.entries.len() + usize::from(target.is_none());
        let target = target.unwrap_or(self.entries.len());
        let mut affected = tx.indices(count)?;
        let mut discovered = tx.marks(count)?;
        let mut active = tx.marks(count)?;
        affected.push(target);
        discovered[target] = 1;
        let mut position = 0;
        while position < affected.len() {
            tx.tick(1)?;
            if let Some(entry) = self.entries.get(affected[position]) {
                for key in &entry.callees {
                    tx.lookup(self.index.len())?;
                    let index = *self.index.get(key).ok_or_else(|| failure(tx.at))?;
                    if discovered[index] == 0 {
                        discovered[index] = 1;
                        affected.push(index);
                    }
                }
            }
            position += 1;
        }
        let mut repeated = false;
        for &root in affected.iter().rev() {
            let cycle = self.path_check(root, target, target_owner, caller, &mut active, tx)?;
            if root == target {
                repeated = cycle;
            }
        }
        let scratch =
            affected.capacity() * size_of::<usize>() + discovered.capacity() + active.capacity();
        drop((affected, discovered, active));
        tx.release(scratch);
        Ok(repeated)
    }
    fn path_check(
        &self,
        root: usize,
        target: usize,
        target_owner: usize,
        caller: usize,
        active: &mut [u8],
        tx: &mut Transaction,
    ) -> Result<bool, Diagnostic> {
        #[derive(Clone, Copy)]
        struct Frame {
            entry: usize,
            next: usize,
        }
        let mut path = [Frame {
            entry: root,
            next: 0,
        }; 65];
        let mut depth = 1;
        let mut repeated = false;
        let owner = |index: usize| {
            self.entries
                .get(index)
                .map_or(target_owner, |entry| entry.owner)
        };
        active[owner(root)] = 1;
        while depth > 0 {
            tx.tick(1)?;
            let frame = &mut path[depth - 1];
            let ordinary = self
                .entries
                .get(frame.entry)
                .map_or(&[][..], |entry| entry.callers.as_slice());
            let next = if frame.next < ordinary.len() {
                tx.lookup(self.index.len())?;
                Some(
                    *self
                        .index
                        .get(&ordinary[frame.next])
                        .ok_or_else(|| failure(tx.at))?,
                )
            } else if frame.entry == target && frame.next == ordinary.len() {
                Some(caller)
            } else {
                None
            };
            frame.next += 1;
            let Some(next) = next else {
                active[owner(frame.entry)] = 0;
                depth -= 1;
                continue;
            };
            if active[owner(next)] != 0 {
                repeated = true;
                continue;
            }
            if depth == 64 {
                return Err(type_diagnostics::limit(
                    "task capture call depth",
                    64,
                    65,
                    "R058",
                    tx.at,
                ));
            }
            path[depth] = Frame {
                entry: next,
                next: 0,
            };
            active[owner(next)] = 1;
            depth += 1;
        }
        Ok(repeated)
    }
}
#[cfg(test)]
mod tests;

#[cfg(test)]
mod generic_tests;
