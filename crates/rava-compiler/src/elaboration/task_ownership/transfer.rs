//! One admitted worklist solves checked bodies, then replays settled boundaries.
use super::storage::{
    AdmittedTask,
    working::{AggregateOrder, ScratchId, TransferScratch},
};
use super::worklist::{CallSite, TaskWorklist, TransferKey};
use super::*;
use crate::elaboration::checked_rows::store::CheckedRowStore;
use std::mem::size_of;
mod callbacks;
mod calls;
mod entry_forwarder;
mod evidence;
mod expressions;
mod flow;
mod frames;
mod literal_bindings;
mod memo;
mod repeat_memo;
mod repeat_routes;
mod replay;
mod statements;
mod types;
use flow::{Flow, Outcome, State};
use frames::{Frame, Instruction, Node};

pub(super) struct FormalObligation<'a, 'm> {
    pub(super) key: TransferKey,
    pub(super) function: TaskFunction<'a, 'm>,
    pub(super) source: &'a Expr,
    pub(super) operation: &'a str,
    pub(super) reason: Reason,
    pub(super) callback: Option<TaskFunction<'a, 'm>>,
    pub(super) dependencies: Vec<FormalGeneric<'a, 'm>>,
}
pub(super) struct DeclarationChecks<'a, 'm> {
    obligations: AdmittedTask<Vec<FormalObligation<'a, 'm>>>,
}
impl<'a, 'm> DeclarationChecks<'a, 'm> {
    #[cfg(test)]
    pub(super) fn obligations(&self) -> &[FormalObligation<'a, 'm>] {
        self.obligations.value()
    }
}
pub(super) struct ConcreteTaskChecks<'roots, 'a, 'm, 'originals> {
    roots: &'roots [TaskFunction<'a, 'm>],
    store: Option<&'a CheckedRowStore<'originals>>,
}
impl ConcreteTaskChecks<'_, '_, '_, '_> {
    pub(super) fn validates(
        &self,
        roots: &[TaskFunction<'_, '_>],
        store: Option<&CheckedRowStore<'_>>,
    ) -> bool {
        std::ptr::eq(self.roots, roots)
            && match (self.store, store) {
                (Some(left), Some(right)) => std::ptr::eq(left, right),
                (None, None) => true,
                _ => false,
            }
    }
}
pub(super) struct TaskChecks<'roots, 'a, 'm, 'originals> {
    _declarations: DeclarationChecks<'a, 'm>,
    concrete: Option<ConcreteTaskChecks<'roots, 'a, 'm, 'originals>>,
    #[cfg(test)]
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
    #[cfg(test)]
    work: usize,
}
impl TaskChecks<'_, '_, '_, '_> {
    #[cfg(test)]
    pub(super) fn declarations(&self) -> &DeclarationChecks<'_, '_> {
        &self._declarations
    }
    pub(super) fn concrete(&self) -> Option<&ConcreteTaskChecks<'_, '_, '_, '_>> {
        self.concrete.as_ref()
    }
    #[cfg(test)]
    pub(super) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(super) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
    #[cfg(test)]
    pub(super) fn work(&self) -> usize {
        self.work
    }
    pub(super) fn require_concrete(&self, at: Span) -> Result<(), Diagnostic> {
        if self.concrete.is_some() {
            Ok(())
        } else {
            Err(failure(
                "Concrete task checking needs every actual formal obligation discharged.",
                at,
            ))
        }
    }
}
struct Observation<'a, 'm> {
    key: TransferKey,
    function: TaskFunction<'a, 'm>,
    source: &'a Expr,
    operation: &'a str,
    reason: Reason,
    value: ScratchId,
    callback: Option<TaskFunction<'a, 'm>>,
}
struct TypeMemo<'a, 'm> {
    function: TaskFunction<'a, 'm>,
    ty: &'a Ty,
    kind: QueryKind,
    facts: ScratchId,
    value: ScratchId,
    template: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum QueryKind {
    Type,
    TaskResult,
}
struct Transfer<'roots, 'a, 'm, 'originals> {
    roots: &'roots [TaskFunction<'a, 'm>],
    store: Option<&'a CheckedRowStore<'originals>>,
    worklist: TaskWorklist<'a, 'm>,
    arena: TransferScratch<'a, 'm>,
    baseline: usize,
    fixed: usize,
    dynamic: usize,
    observations: Vec<Observation<'a, 'm>>,
    memo: Vec<TypeMemo<'a, 'm>>,
    empty_types: Vec<types::RetainedEmpty<'a, 'm>>,
    literal_runs: Vec<literal_bindings::LiteralRun<'a>>,
    repeats: Vec<repeat_memo::RepeatMemo<'a, 'm>>,
    aggregate_orders: Vec<AdmittedTask<AggregateOrder<'a>>>,
    #[cfg(test)]
    ordinary_repeats: bool,
    key: Option<TransferKey>,
    function: Option<TaskFunction<'a, 'm>>,
    generic: Option<ScratchId>,
    replay: bool,
}
fn failure(detail: &str, at: Span) -> Diagnostic {
    interface_concepts::reference_failure("task body transfer", detail, at)
}
const MAXIMUM: usize = crate::package::interface::admission::MAXIMUM;
fn fixed_workspace() -> usize {
    size_of::<Transfer<'_, '_, '_, '_>>()
        - size_of::<TaskWorklist<'_, '_>>()
        - size_of::<TransferScratch<'_, '_>>()
        + size_of::<[Frame<'_>; 2]>()
        + size_of::<Instruction<'_>>()
        + size_of::<[Flow; 3]>()
        + size_of::<[Outcome; 4]>()
        + size_of::<[State; 3]>()
        + size_of::<[Option<AdmittedTask<Value<'_, '_>>>; 3]>()
        + size_of::<Option<AdmittedTask<Environment<'_, '_>>>>()
        + size_of::<Option<AdmittedTask<CellStore<'_, '_>>>>()
        + size_of::<Option<AdmittedTask<GenericFacts<'_, '_>>>>()
        + size_of::<[Value<'_, '_>; 2]>()
        + size_of::<Environment<'_, '_>>()
        + size_of::<CellStore<'_, '_>>()
        + size_of::<GenericFacts<'_, '_>>()
        + size_of::<[usize; 24]>()
        + evidence::workspace()
        + entry_forwarder::workspace()
        + calls::workspace()
        + size_of::<storage::report::Inspection<'_, '_>>()
        + size_of::<FormalObligation<'_, '_>>()
        + size_of::<Vec<FormalObligation<'_, '_>>>()
        + size_of::<[bool; 4]>()
        + size_of::<TaskChecks<'_, '_, '_, '_>>()
        + size_of::<TypeMemo<'_, '_>>()
        + size_of::<[ScratchId; 4]>()
        + size_of::<Option<AdmittedTask<bool>>>()
        + memo::qualification_workspace()
        + repeat_memo::workspace()
        + repeat_routes::workspace()
        + literal_bindings::workspace()
        + size_of::<(
            Vec<types::RetainedEmpty<'_, '_>>,
            [usize; 10],
            Span,
            Result<(), std::collections::TryReserveError>,
            [Result<(), Diagnostic>; 6],
            (
                &mut Transfer<'_, '_, '_, '_>,
                &mut Vec<types::RetainedEmpty<'_, '_>>,
                &mut usize,
                [&usize; 2],
                &Span,
            ),
        )>()
        + size_of::<(
            Vec<u8>,
            [usize; 5],
            Result<(), std::collections::TryReserveError>,
            [Result<(), Diagnostic>; 4],
            (
                &mut Transfer<'_, '_, '_, '_>,
                &mut Vec<u8>,
                &mut usize,
                &Vec<u8>,
                &usize,
                &Span,
            ),
        )>()
        + size_of::<[AdmittedTask<AggregateOrder<'_>>; 2]>()
        + size_of::<Vec<AdmittedTask<AggregateOrder<'_>>>>()
        + size_of::<Option<usize>>()
        + size_of::<Result<AdmittedTask<AggregateOrder<'_>>, Diagnostic>>()
}
impl<'roots, 'a, 'm, 'originals> Transfer<'roots, 'a, 'm, 'originals> {
    fn scratch(&self) -> usize {
        self.dynamic.saturating_add(self.arena.metadata_bytes())
    }
    fn external(&self) -> usize {
        self.baseline + self.fixed + self.dynamic + self.worklist.metadata_bytes()
    }
    fn all_live(&self) -> usize {
        self.external() + self.arena.metadata_bytes()
    }
    fn charge(&mut self, amount: usize, at: Span) -> Result<(), Diagnostic> {
        self.worklist.charge_transfer(amount, self.scratch(), at)
    }
    fn reserve(&mut self, bytes: usize, at: Span) -> Result<(), Diagnostic> {
        self.worklist
            .charge_transfer(0, self.scratch().saturating_add(bytes), at)?;
        self.dynamic = self
            .dynamic
            .checked_add(bytes)
            .ok_or_else(|| failure("Task backing must have a finite receipt.", at))?;
        Ok(())
    }
    fn release(&mut self, bytes: usize) {
        self.dynamic = self
            .dynamic
            .checked_sub(bytes)
            .expect("live task transfer receipt");
    }
    fn prepare_empty_types(&mut self, at: Span) -> Result<(), Diagnostic> {
        self.charge(6, at)?;
        let length = self.empty_types.len();
        let requested = length.saturating_add(32).min(MAX_MATERIALIZED_TYPE_NODES);
        if self.empty_types.capacity() >= requested {
            return Ok(());
        }
        let capacity = requested
            .next_power_of_two()
            .min(MAX_MATERIALIZED_TYPE_NODES);
        let bytes = capacity.saturating_mul(size_of::<types::RetainedEmpty<'_, '_>>());
        self.reserve(bytes, at)?;
        let mut admitted = bytes;
        let mut replacement = Vec::new();
        let prepared = (|| {
            replacement.try_reserve_exact(capacity).map_err(|_| {
                type_diagnostics::limit(
                    "task summary metadata bytes",
                    MAXIMUM,
                    MAXIMUM + 1,
                    "R058",
                    at,
                )
            })?;
            let extra = (replacement.capacity() - capacity)
                .saturating_mul(size_of::<types::RetainedEmpty<'_, '_>>());
            self.reserve(extra, at)?;
            admitted += extra;
            self.charge(
                length
                    .saturating_mul(
                        size_of::<types::RetainedEmpty<'_, '_>>().div_ceil(size_of::<usize>()),
                    )
                    .saturating_add(3),
                at,
            )
        })();
        if let Err(error) = prepared {
            drop(replacement);
            self.release(admitted);
            return Err(error);
        }
        let old_bytes = self.empty_types.capacity() * size_of::<types::RetainedEmpty<'_, '_>>();
        replacement.append(&mut self.empty_types);
        let previous = std::mem::replace(&mut self.empty_types, replacement);
        drop(previous);
        self.release(old_bytes);
        Ok(())
    }
    fn grow<T>(&mut self, values: &mut Vec<T>, at: Span) -> Result<(), Diagnostic> {
        if values.len() < values.capacity() {
            return Ok(());
        }
        let capacity = values.len().saturating_mul(2).max(4);
        let bytes = capacity.saturating_mul(size_of::<T>());
        self.reserve(bytes, at)?;
        let mut admitted = bytes;
        let mut replacement = Vec::new();
        let prepared = (|| {
            replacement.try_reserve_exact(capacity).map_err(|_| {
                type_diagnostics::limit(
                    "task summary metadata bytes",
                    MAXIMUM,
                    MAXIMUM + 1,
                    "R058",
                    at,
                )
            })?;
            let extra = (replacement.capacity() - capacity).saturating_mul(size_of::<T>());
            self.reserve(extra, at)?;
            admitted += extra;
            self.charge(
                values
                    .len()
                    .saturating_mul(size_of::<T>().div_ceil(size_of::<usize>()))
                    .saturating_add(2),
                at,
            )
        })();
        if let Err(error) = prepared {
            drop(replacement);
            self.release(admitted);
            return Err(error);
        }
        let old_bytes = values.capacity() * size_of::<T>();
        replacement.append(values);
        *values = replacement;
        self.release(old_bytes);
        Ok(())
    }
    fn drop_vector<T>(&mut self, values: Vec<T>) {
        let bytes = values.capacity() * size_of::<T>();
        drop(values);
        self.release(bytes);
    }
    fn remove(&mut self, id: ScratchId, at: Span) -> Result<(), Diagnostic> {
        let external = self.external();
        self.arena
            .remove(id, external, at, &mut self.worklist.storage_session())
    }
    fn copy(&mut self, id: ScratchId, at: Span) -> Result<ScratchId, Diagnostic> {
        let external = self.external();
        self.arena
            .copy(id, external, at, &mut self.worklist.storage_session())
    }
    fn join(
        &mut self,
        left: ScratchId,
        right: ScratchId,
        at: Span,
    ) -> Result<ScratchId, Diagnostic> {
        let external = self.external();
        self.arena.join(
            left,
            right,
            external,
            at,
            &mut self.worklist.storage_session(),
        )
    }
    fn join_value_in_place(
        &mut self,
        target: ScratchId,
        right: ScratchId,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        let external = self.external();
        self.arena.join_value_in_place(
            target,
            right,
            external,
            at,
            &mut self.worklist.storage_session(),
        )
    }
    fn unit(&mut self, at: Span) -> Result<ScratchId, Diagnostic> {
        let external = self.external();
        self.arena.insert_value(
            &Value::default(),
            external,
            at,
            &mut self.worklist.storage_session(),
        )
    }
    fn empty_environment(&mut self, at: Span) -> Result<ScratchId, Diagnostic> {
        let external = self.external();
        self.arena.insert_environment(
            &Environment::new(),
            external,
            at,
            &mut self.worklist.storage_session(),
        )
    }
    fn empty_store(&mut self, at: Span) -> Result<ScratchId, Diagnostic> {
        let external = self.external();
        self.arena.insert_store(
            &CellStore::new(),
            external,
            at,
            &mut self.worklist.storage_session(),
        )
    }
    fn bind(
        &mut self,
        env: ScratchId,
        binding: usize,
        value: ScratchId,
        at: Span,
    ) -> Result<(), Diagnostic> {
        let external = self.external();
        self.arena.bind(
            env,
            binding,
            value,
            external,
            at,
            &mut self.worklist.storage_session(),
        )
    }
    fn project(&mut self, value: ScratchId, name: &str, at: Span) -> Result<ScratchId, Diagnostic> {
        let external = self.external();
        self.arena.project(
            value,
            name,
            external,
            at,
            &mut self.worklist.storage_session(),
        )
    }
    fn element(&mut self, value: ScratchId, at: Span) -> Result<ScratchId, Diagnostic> {
        let external = self.external();
        self.arena
            .element(value, external, at, &mut self.worklist.storage_session())
    }
    fn prune(&mut self, value: ScratchId, at: Span) -> Result<(), Diagnostic> {
        let external = self.external();
        self.arena
            .prune(value, external, at, &mut self.worklist.storage_session())
    }
    fn aggregate(
        &mut self,
        parent: ScratchId,
        child: ScratchId,
        field: Option<&str>,
        at: Span,
    ) -> Result<(), Diagnostic> {
        let external = self.external();
        self.arena.aggregate(
            parent,
            child,
            field,
            external,
            at,
            &mut self.worklist.storage_session(),
        )
    }
    fn aggregate_order(&mut self, expression: &'a Expr) -> Result<usize, Diagnostic> {
        let at = expression.span;
        let mut found = None;
        for index in 0..self.aggregate_orders.len() {
            self.charge(4, at)?;
            if std::ptr::eq(
                self.aggregate_orders[index].value().expression(),
                expression,
            ) {
                found = Some(index);
                break;
            }
        }
        let index = match found {
            Some(index) => index,
            None => {
                self.charge(3, at)?;
                if self.aggregate_orders.len() >= MAX_MATERIALIZED_TYPE_NODES {
                    return Err(type_diagnostics::limit(
                        "task aggregate order entries",
                        MAX_MATERIALIZED_TYPE_NODES,
                        self.aggregate_orders.len() + 1,
                        "R058",
                        at,
                    ));
                }
                let retained = self.all_live();
                let candidate = self
                    .worklist
                    .storage_session()
                    .aggregate_order(expression, retained, at)?;
                let bytes = candidate.backing_bytes();
                self.reserve(bytes, at)?;
                let mut orders = std::mem::take(&mut self.aggregate_orders);
                let prepared = (|| {
                    self.grow(&mut orders, at)?;
                    self.charge(4, at)
                })();
                self.aggregate_orders = orders;
                if let Err(error) = prepared {
                    drop(candidate);
                    self.release(bytes);
                    return Err(error);
                }
                let index = self.aggregate_orders.len();
                self.aggregate_orders.push(candidate);
                index
            }
        };
        Ok(index)
    }
    fn pure_aggregate(
        &mut self,
        environment: ScratchId,
        expression: &'a Expr,
        depth: usize,
    ) -> Result<Option<ScratchId>, Diagnostic> {
        let at = expression.span;
        let index = self.aggregate_order(expression)?;
        self.charge(2, at)?;
        if !self.aggregate_orders[index].value().eligible() {
            return Ok(None);
        }
        let external = self.external();
        self.arena.pure_aggregate_ordered(
            environment,
            self.aggregate_orders[index].value(),
            depth,
            external,
            expression.span,
            &mut self.worklist.storage_session(),
        )
    }
    fn aggregate_operands(
        &mut self,
        operands: &[ScratchId],
        kind: &Kind,
        at: Span,
    ) -> Result<ScratchId, Diagnostic> {
        let external = self.external();
        self.arena.aggregate_operands(
            operands,
            |index| match kind {
                Kind::Record(fields) => Some(fields[index].0.as_str()),
                Kind::Pair(..) => Some(if index == 0 { "left" } else { "right" }),
                _ => None,
            },
            external,
            at,
            &mut self.worklist.storage_session(),
        )
    }
    fn adopt_value(
        &mut self,
        candidate: AdmittedTask<Value<'a, 'm>>,
        at: Span,
    ) -> Result<ScratchId, Diagnostic> {
        let external = self.external() + candidate.metadata_bytes();
        let mut candidate = Some(candidate);
        self.arena.adopt_value(
            &mut candidate,
            external,
            at,
            &mut self.worklist.storage_session(),
        )
    }
    fn adopt_generics(
        &mut self,
        candidate: AdmittedTask<GenericFacts<'a, 'm>>,
        at: Span,
    ) -> Result<ScratchId, Diagnostic> {
        let external = self.external() + candidate.metadata_bytes();
        let mut candidate = Some(candidate);
        self.arena.adopt_generics(
            &mut candidate,
            external,
            at,
            &mut self.worklist.storage_session(),
        )
    }
    fn binding(
        &mut self,
        env: ScratchId,
        binding: &'a Binding,
        at: Span,
    ) -> Result<ScratchId, Diagnostic> {
        let external = self.external();
        match self.arena.copy_binding(
            env,
            binding.id,
            external,
            at,
            &mut self.worklist.storage_session(),
        )? {
            Some(value) => Ok(value),
            None => self.typed(&binding.ty, binding.span),
        }
    }
    fn binding_project(
        &mut self,
        env: ScratchId,
        binding: &'a Binding,
        field: &str,
        at: Span,
    ) -> Result<ScratchId, Diagnostic> {
        let external = self.external();
        match self.arena.project_binding(
            env,
            binding.id,
            field,
            external,
            at,
            &mut self.worklist.storage_session(),
        )? {
            Some(value) => Ok(value),
            None => {
                let value = self.typed(&binding.ty, binding.span)?;
                let projected = self.project(value, field, at)?;
                self.remove(value, at)?;
                Ok(projected)
            }
        }
    }
}

pub(super) fn check<'roots, 'a, 'm, 'originals>(
    roots: &'roots [TaskFunction<'a, 'm>],
    store: Option<&'a CheckedRowStore<'originals>>,
    baseline: usize,
    at: Span,
) -> Result<TaskChecks<'roots, 'a, 'm, 'originals>, Diagnostic> {
    let fixed = fixed_workspace();
    let worklist = TaskWorklist::new(baseline.saturating_add(fixed), at)?;
    let arena = TransferScratch::new(
        baseline
            .saturating_add(fixed)
            .saturating_add(worklist.metadata_bytes()),
        at,
    )?;
    let mut transfer = Transfer {
        roots,
        store,
        worklist,
        arena,
        baseline,
        fixed,
        dynamic: 0,
        observations: Vec::new(),
        memo: Vec::new(),
        empty_types: Vec::new(),
        literal_runs: Vec::new(),
        repeats: Vec::new(),
        aggregate_orders: Vec::new(),
        #[cfg(test)]
        ordinary_repeats: false,
        key: None,
        function: None,
        generic: None,
        replay: false,
    };
    transfer.charge(0, at)?;
    transfer.seed(at)?;
    transfer.settle(at)?;
    let declarations = transfer.conclusions(at)?;
    transfer.charge(roots.len().saturating_mul(2), at)?;
    let concrete = roots
        .iter()
        .any(|root| root.body().signature.rigids.is_empty())
        .then_some(ConcreteTaskChecks { roots, store });
    #[cfg(test)]
    let metadata_bytes =
        size_of::<TaskChecks<'_, '_, '_, '_>>() + declarations.obligations.backing_bytes();
    let peak_metadata_bytes = transfer
        .worklist
        .peak_metadata_bytes()
        .max(transfer.all_live() + declarations.obligations.metadata_bytes());
    #[cfg(test)]
    let work = transfer.worklist.work();
    Ok(TaskChecks {
        _declarations: declarations,
        concrete,
        #[cfg(test)]
        metadata_bytes,
        peak_metadata_bytes,
        #[cfg(test)]
        work,
    })
}

#[cfg(test)]
mod tests;
