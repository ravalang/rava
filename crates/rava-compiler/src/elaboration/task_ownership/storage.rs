//! Owned task summaries are admitted beside their input and retained callers.
use super::*;
use std::{
    collections::btree_map,
    mem::{align_of, size_of},
    slice,
};
pub(super) mod building;
mod equality;
#[cfg(test)]
mod formal_tests;
mod merging;
pub(super) mod report;
pub(super) mod shared;
mod sorted_fields;
pub(super) mod working;

fn workspace() -> usize {
    size_of::<Budget>()
        + 2 * size_of::<Frame<'_, '_, '_>>()
        + size_of::<Value<'_, '_>>()
        + size_of::<CellSite>()
        + size_of::<CellState<'_, '_>>()
        + size_of::<String>()
        + size_of::<Vec<Frame<'_, '_, '_>>>()
        + 2 * size_of::<merging::Map<'_, CellSite, CellState<'_, '_>>>()
        + 2 * size_of::<merging::Cells<'_>>()
        + size_of::<RootInputWorkspace<'_, '_, '_>>()
        + formal_workspace()
}

type RootInputWorkspace<'input, 'a, 'm> = (
    [Option<&'input Value<'a, 'm>>; 2],
    [Option<&'input FormalSet<'a, 'm>>; 2],
    Input<'input, 'a, 'm>,
    bool,
    [usize; 3],
);

type FormalWorkspace<'input, 'a, 'm> = (
    [Option<&'input FormalSet<'a, 'm>>; 2],
    FormalSet<'a, 'm>,
    BTreeSet<FormalKey>,
    [FormalGeneric<'a, 'm>; 2],
    [FormalKey; 3],
    [slice::Iter<'input, FormalGeneric<'a, 'm>>; 2],
    std::iter::Flatten<std::array::IntoIter<Option<&'input FormalSet<'a, 'm>>, 2>>,
    [usize; 5],
    Result<bool, Diagnostic>,
);
fn formal_workspace() -> usize {
    size_of::<FormalWorkspace<'_, '_, '_>>() + size_of::<GenericWorkspace<'_, '_, '_>>()
}
type GenericWorkspace<'input, 'a, 'm> = (
    [Option<&'input GenericFacts<'a, 'm>>; 2],
    GenericFacts<'a, 'm>,
    std::iter::Enumerate<slice::Iter<'input, Value<'a, 'm>>>,
    std::iter::Zip<slice::Iter<'input, Value<'a, 'm>>, slice::Iter<'input, Value<'a, 'm>>>,
    Input<'input, 'a, 'm>,
    [usize; 2],
);

const MAXIMUM: usize = crate::package::interface::admission::MAXIMUM;

pub(super) struct AdmittedTask<T> {
    value: T,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
    work: usize,
}
impl<T> AdmittedTask<T> {
    pub(super) fn value(&self) -> &T {
        &self.value
    }
    pub(super) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(super) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
    pub(super) fn work(&self) -> usize {
        self.work
    }
    pub(super) fn backing_bytes(&self) -> usize {
        self.metadata_bytes - size_of::<Self>()
    }
}

struct Budget {
    baseline: usize,
    used: usize,
    peak: usize,
    work: usize,
    values: usize,
    sites: usize,
    at: Span,
}
impl Budget {
    fn new<T>(baseline: usize, at: Span) -> Result<Self, Diagnostic> {
        let mut result = Self {
            baseline,
            used: 0,
            peak: 0,
            work: 0,
            values: 0,
            sites: 0,
            at,
        };
        result.reserve(size_of::<AdmittedTask<T>>())?;
        // Fixed builder temporaries beside the retained container and heap frames.
        result.reserve(workspace())?;
        Ok(result)
    }
    fn failure(&self, resource: &str, maximum: usize, observed: usize) -> Diagnostic {
        type_diagnostics::limit(resource, maximum, observed, "R058", self.at)
    }
    fn reserve(&mut self, amount: usize) -> Result<(), Diagnostic> {
        let used = self.used.saturating_add(amount);
        let observed = self.baseline.saturating_add(used);
        if observed > MAXIMUM {
            return Err(self.failure("task summary metadata bytes", MAXIMUM, observed));
        }
        self.used = used;
        self.peak = self.peak.max(used);
        Ok(())
    }
    fn release(&mut self, bytes: usize) {
        self.used = self.used.checked_sub(bytes).expect("admitted task storage");
    }
    fn tick(&mut self, amount: usize) -> Result<(), Diagnostic> {
        self.work = self.work.saturating_add(amount);
        if self.work > MAX_WORK {
            return Err(self.failure("task capture analysis steps", MAX_WORK, self.work));
        }
        Ok(())
    }
    fn enter(&mut self, depth: usize) -> Result<(), Diagnostic> {
        self.tick(1)?;
        if depth > MAX_TYPE_DEPTH {
            return Err(self.failure("task capture type levels", MAX_TYPE_DEPTH, depth));
        }
        self.values += 1;
        if self.values > MAX_MATERIALIZED_TYPE_NODES {
            return Err(self.failure(
                "task capture nodes",
                MAX_MATERIALIZED_TYPE_NODES,
                self.values,
            ));
        }
        Ok(())
    }
    fn allocation(&self) -> Diagnostic {
        self.failure(
            "task summary metadata bytes",
            MAXIMUM,
            MAXIMUM.saturating_add(1),
        )
    }
    fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, Diagnostic> {
        self.reserve(count.saturating_mul(size_of::<T>()))?;
        let mut result = Vec::new();
        result
            .try_reserve_exact(count)
            .map_err(|_| self.allocation())?;
        self.reserve((result.capacity() - count).saturating_mul(size_of::<T>()))?;
        Ok(result)
    }
    fn text(&mut self, input: &str) -> Result<String, Diagnostic> {
        self.tick(1usize.saturating_add(input.len()))?;
        self.reserve(input.len())?;
        let mut result = String::new();
        result
            .try_reserve_exact(input.len())
            .map_err(|_| self.allocation())?;
        self.reserve(result.capacity() - input.len())?;
        result.push_str(input);
        Ok(result)
    }
    fn tree<K, V>(&mut self, count: usize) -> Result<(), Diagnostic> {
        self.reserve(tree_bytes::<K, V>(count))
    }
    fn numeric_lookup(&mut self, count: usize) -> Result<(), Diagnostic> {
        self.tick(1 + crate::package::interface::admission::btree_comparisons(count))
    }
    fn string_lookup(&mut self, count: usize, bytes: usize) -> Result<(), Diagnostic> {
        let comparisons = crate::package::interface::admission::btree_comparisons(count);
        self.tick(
            1usize.saturating_add(comparisons.saturating_mul(1usize.saturating_add(2 * bytes))),
        )
    }
    fn site_lookup(&mut self, count: usize, calls: usize) -> Result<(), Diagnostic> {
        let comparisons = crate::package::interface::admission::btree_comparisons(count);
        self.tick(
            1usize.saturating_add(comparisons.saturating_mul(10usize.saturating_add(4 * calls))),
        )
    }
    fn formal_lookup(&mut self, count: usize) -> Result<(), Diagnostic> {
        let mut height = 1usize;
        let mut minimum = 11usize;
        while count >= minimum {
            height += 1;
            minimum = minimum.saturating_mul(6).saturating_add(5);
            if minimum == usize::MAX {
                break;
            }
        }
        // Four scalar components per key, at most eleven comparisons per node.
        self.tick(1 + 44 * height)
    }
    fn site(&mut self, input: &CellSite) -> Result<CellSite, Diagnostic> {
        self.tick(1usize.saturating_add(input.calls.len()))?;
        self.sites += 1;
        if self.sites > MAX_MATERIALIZED_TYPE_NODES {
            return Err(self.failure(
                "task capture cell sites",
                MAX_MATERIALIZED_TYPE_NODES,
                self.sites,
            ));
        }
        if input.calls.len() > 64 {
            return Err(self.failure("task capture call depth", 64, input.calls.len()));
        }
        let mut calls = self.vector(input.calls.len())?;
        calls.extend_from_slice(&input.calls);
        Ok(CellSite {
            allocation: input.allocation,
            calls,
            owner: input.owner,
            context: input.context,
        })
    }
    fn finish<T>(mut self, value: T) -> AdmittedTask<T> {
        self.release(workspace());
        AdmittedTask {
            value,
            metadata_bytes: self.used,
            peak_metadata_bytes: self.peak,
            work: self.work,
        }
    }
}

pub(super) fn tree_bytes<K, V>(count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    // Rust 1.96: eleven key/value slots and twelve child pointers, with at least
    // five entries in non-root nodes. The bound includes internal/leaf alignment
    // and temporary insertion splits; empty trees built here retain no root.
    let alignment = align_of::<K>()
        .max(align_of::<V>())
        .max(align_of::<usize>());
    let node = 13usize
        .saturating_mul(size_of::<usize>())
        .saturating_add(4)
        .saturating_add(11usize.saturating_mul(size_of::<K>().saturating_add(size_of::<V>())))
        .saturating_add(6usize.saturating_mul(alignment));
    (1usize.saturating_add(count.saturating_sub(1) / 5)).saturating_mul(node)
}

enum Destination<'input> {
    Root,
    Field(&'input str),
    Item,
    Capture(usize),
    Generic,
}

fn formal_failure(at: Span) -> Diagnostic {
    interface_concepts::reference_failure(
        "task generic fact",
        "The formal fact needs its exact checked declaration, generic ordinal and rigid.",
        at,
    )
}
fn check_formal(atom: FormalGeneric<'_, '_>, budget: &mut Budget) -> Result<(), Diagnostic> {
    budget.tick(4)?;
    if atom.function.body().signature.rigids.get(atom.ordinal) != Some(&atom.rigid) {
        return Err(formal_failure(budget.at));
    }
    Ok(())
}
fn check_formals(input: &FormalSet<'_, '_>, budget: &mut Budget) -> Result<(), Diagnostic> {
    budget.tick(1)?;
    if input.encounter.len() != input.membership.len() {
        return Err(formal_failure(budget.at));
    }
    // Prove that the encounter inventory is exact without traversing address
    // order. Its temporary membership owner drops before candidate construction.
    let bytes = tree_bytes::<FormalKey, ()>(input.encounter.len());
    budget.reserve(bytes)?;
    let mut seen = BTreeSet::new();
    for atom in &input.encounter {
        check_formal(*atom, budget)?;
        budget.formal_lookup(input.membership.len())?;
        if !input.membership.contains(&atom.key()) {
            return Err(formal_failure(budget.at));
        }
        budget.formal_lookup(seen.len())?;
        if !seen.insert(atom.key()) {
            return Err(formal_failure(budget.at));
        }
    }
    drop(seen);
    budget.release(bytes);
    Ok(())
}
fn build_formals<'a, 'm>(
    left: Option<&FormalSet<'a, 'm>>,
    right: Option<&FormalSet<'a, 'm>>,
    budget: &mut Budget,
) -> Result<FormalSet<'a, 'm>, Diagnostic> {
    budget.tick(1)?;
    let mut count = left.map_or(0, |set| set.encounter.len());
    for input in [left, right].into_iter().flatten() {
        check_formals(input, budget)?;
    }
    if let Some(right) = right {
        for atom in &right.encounter {
            budget.tick(1)?;
            let known = if let Some(left) = left {
                budget.formal_lookup(left.membership.len())?;
                left.membership.contains(&atom.key())
            } else {
                false
            };
            count = count.saturating_add(usize::from(!known));
        }
    }
    budget.tree::<FormalKey, ()>(count)?;
    let mut result = FormalSet {
        membership: BTreeSet::new(),
        encounter: budget.vector(count)?,
    };
    for input in [left, right].into_iter().flatten() {
        for atom in &input.encounter {
            budget.formal_lookup(result.membership.len())?;
            if result.membership.insert(atom.key()) {
                budget.tick(1)?;
                result.encounter.push(*atom);
            }
        }
    }
    if result.encounter.len() != count {
        return Err(formal_failure(budget.at));
    }
    Ok(result)
}
#[cfg(test)]
fn build_formal_value<'a, 'm>(
    function: TaskFunction<'a, 'm>,
    ordinal: usize,
    budget: &mut Budget,
) -> Result<Value<'a, 'm>, Diagnostic> {
    build_formal_value_at(function, ordinal, 0, budget)
}
fn build_formal_value_at<'a, 'm>(
    function: TaskFunction<'a, 'm>,
    ordinal: usize,
    depth: usize,
    budget: &mut Budget,
) -> Result<Value<'a, 'm>, Diagnostic> {
    budget.enter(depth)?;
    budget.tick(3)?;
    let rigid = *function
        .body()
        .signature
        .rigids
        .get(ordinal)
        .ok_or_else(|| formal_failure(budget.at))?;
    let atom = FormalGeneric {
        function,
        ordinal,
        rigid,
    };
    budget.tree::<FormalKey, ()>(1)?;
    let mut formals = FormalSet {
        membership: BTreeSet::new(),
        encounter: budget.vector(1)?,
    };
    budget.formal_lookup(0)?;
    formals.membership.insert(atom.key());
    budget.tick(1)?;
    formals.encounter.push(atom);
    Ok(Value {
        formals,
        ..Value::default()
    })
}
#[derive(Clone, Copy)]
enum Input<'input, 'a, 'm> {
    Copy(&'input Value<'a, 'm>),
    Join(Option<&'input Value<'a, 'm>>, &'input Value<'a, 'm>),
    Project {
        selected: Option<&'input Value<'a, 'm>>,
        parent: &'input Value<'a, 'm>,
    },
}
impl<'input, 'a, 'm> Input<'input, 'a, 'm> {
    fn parts(self) -> (Option<&'input Value<'a, 'm>>, Option<&'input Value<'a, 'm>>) {
        match self {
            Self::Copy(value) => (Some(value), None),
            Self::Join(left, right) => (left, Some(right)),
            Self::Project { selected, .. } => (selected, None),
        }
    }
    fn merged(left: Option<&'input Value<'a, 'm>>, right: Option<&'input Value<'a, 'm>>) -> Self {
        match right {
            Some(right) => Self::Join(left, right),
            None => Self::Copy(left.expect("one-sided merge value")),
        }
    }
}
struct Frame<'input, 'a, 'm> {
    value: Value<'a, 'm>,
    field_values: Vec<(String, Value<'a, 'm>)>,
    fields: merging::Map<'input, String, Value<'a, 'm>>,
    items: merging::Sequence<'input, Value<'a, 'm>>,
    closures: merging::Sequence<'input, Closure<'a, 'm>>,
    captures: Option<btree_map::Iter<'input, usize, Value<'a, 'm>>>,
    generics: slice::Iter<'input, Value<'a, 'm>>,
    destination: Destination<'input>,
}
impl<'input, 'a, 'm> Frame<'input, 'a, 'm> {
    fn new(
        input: Input<'input, 'a, 'm>,
        destination: Destination<'input>,
        depth: usize,
        budget: &mut Budget,
    ) -> Result<Self, Diagnostic> {
        budget.enter(depth)?;
        let (left, right) = input.parts();
        let (formal_left, formal_right, local) = match input {
            Input::Project { selected, parent } => (
                selected.map(|value| &value.formals),
                Some(&parent.formals),
                selected.map_or(parent.local, |value| value.local),
            ),
            _ => (
                left.map(|value| &value.formals),
                right.map(|value| &value.formals),
                left.is_some_and(|value| value.local) || right.is_some_and(|value| value.local),
            ),
        };
        let mut cells = merging::Cells::new(left.map(|v| &v.cells), right.map(|v| &v.cells));
        let fields = merging::Map::new(left.map(|v| &v.fields), right.map(|v| &v.fields));
        let items = merging::Sequence::new(
            left.map_or(&[], |v| v.items.as_slice()),
            right.map_or(&[], |v| v.items.as_slice()),
        );
        let closures = merging::Sequence::new(
            left.map_or(&[], |v| v.closures.as_slice()),
            right.map_or(&[], |v| v.closures.as_slice()),
        );
        let cells_count = cells.count(budget)?;
        let fields_count = fields.count(budget)?;
        budget.tree::<CellSite, ()>(cells_count)?;
        budget.tree::<String, Value<'a, 'm>>(fields_count)?;
        let item_count = items.count(budget)?;
        let closure_count = closures.count(budget)?;
        let mut value = Value {
            local,
            items: budget.vector(item_count)?,
            closures: budget.vector(closure_count)?,
            formals: build_formals(formal_left, formal_right, budget)?,
            ..Value::default()
        };
        while let Some(site) = cells.next(budget)? {
            budget.site_lookup(value.cells.len(), site.calls.len())?;
            value.cells.insert(budget.site(site)?);
        }
        Ok(Self {
            value,
            field_values: budget.vector(fields_count)?,
            fields,
            items,
            closures,
            captures: None,
            generics: [].iter(),
            destination,
        })
    }
    fn next(
        &mut self,
        budget: &mut Budget,
    ) -> Result<Option<(Input<'input, 'a, 'm>, Destination<'input>)>, Diagnostic> {
        if let Some(entry) = self.fields.next(budget)? {
            return Ok(Some((
                Input::merged(entry.left, entry.right),
                Destination::Field(entry.key),
            )));
        }
        if let Some(value) = self.items.next(budget)? {
            return Ok(Some((Input::Copy(value), Destination::Item)));
        }
        loop {
            if let Some(captures) = &mut self.captures
                && let Some((id, value)) = captures.next()
            {
                budget.tick(1)?;
                return Ok(Some((Input::Copy(value), Destination::Capture(*id))));
            }
            if let Some(value) = self.generics.next() {
                budget.tick(1)?;
                return Ok(Some((Input::Copy(value), Destination::Generic)));
            }
            let Some(closure) = self.closures.next(budget)? else {
                return Ok(None);
            };
            budget.tick(1)?;
            budget.tree::<usize, Value<'a, 'm>>(closure.captures.len())?;
            self.value.closures.push(Closure {
                function: closure.function,
                captures: Environment::new(),
                generic_facts: budget.vector(closure.generic_facts.len())?,
            });
            self.captures = Some(closure.captures.iter());
            self.generics = closure.generic_facts.iter();
        }
    }
}

fn copy_value<'a, 'm>(
    input: &Value<'a, 'm>,
    budget: &mut Budget,
) -> Result<Value<'a, 'm>, Diagnostic> {
    build_value(Input::Copy(input), budget)
}
fn build_value<'a, 'm>(
    input: Input<'_, 'a, 'm>,
    budget: &mut Budget,
) -> Result<Value<'a, 'm>, Diagnostic> {
    build_value_inner::<false>(input, 0, budget).map(|(value, _)| value)
}
fn build_value_at<'a, 'm>(
    input: &Value<'a, 'm>,
    depth: usize,
    budget: &mut Budget,
) -> Result<(Value<'a, 'm>, usize), Diagnostic> {
    build_value_inner::<true>(Input::Copy(input), depth, budget)
}
fn build_value_inner<'a, 'm, const OFFSET: bool>(
    input: Input<'_, 'a, 'm>,
    base: usize,
    budget: &mut Budget,
) -> Result<(Value<'a, 'm>, usize), Diagnostic> {
    let mut frames = Vec::new();
    grow(&mut frames, budget)?;
    frames.push(Frame::new(input, Destination::Root, base, budget)?);
    let mut height = 0;
    loop {
        let next = frames.last_mut().expect("root task frame").next(budget)?;
        if let Some((input, destination)) = next {
            // Reject depth before frame growth or any owned child allocation.
            let depth = base.saturating_add(frames.len());
            if depth > MAX_TYPE_DEPTH {
                return Err(budget.failure("task capture type levels", MAX_TYPE_DEPTH, depth));
            }
            grow(&mut frames, budget)?;
            if OFFSET {
                budget.tick(2)?;
                height = height.max(frames.len());
            }
            let frame = Frame::new(input, destination, depth, budget)?;
            frames.push(frame);
            continue;
        }
        let Frame {
            mut value,
            mut field_values,
            destination,
            ..
        } = frames.pop().expect("completed task frame");
        // Completing a frame already includes its container-header control.
        // Empty merge cursors admitted no pair backing and retain the original
        // default map; they need no new sorting or bulk-construction operation.
        if !field_values.is_empty() {
            value.fields = sorted_fields::finish(&mut field_values, budget)?;
        }
        let Some(parent) = frames.last_mut() else {
            let scratch = frames
                .capacity()
                .saturating_mul(size_of::<Frame<'_, '_, '_>>());
            drop(frames);
            budget.release(scratch);
            return Ok((value, height));
        };
        match destination {
            Destination::Field(name) => {
                // merging::Map supplies each unique name in ascending order.
                // Keep the child in the admitted contiguous candidate until the
                // complete frame can bulk-build its already admitted tree.
                budget.tick(2)?;
                parent.field_values.push((budget.text(name)?, value));
            }
            Destination::Item => parent.value.items.push(value),
            Destination::Capture(id) => {
                let captures = &mut parent
                    .value
                    .closures
                    .last_mut()
                    .expect("selected closure")
                    .captures;
                budget.numeric_lookup(captures.len())?;
                captures.insert(id, value);
            }
            Destination::Generic => parent
                .value
                .closures
                .last_mut()
                .expect("selected closure")
                .generic_facts
                .push(value),
            Destination::Root => unreachable!("root frame has no parent"),
        }
    }
}
fn grow<T>(frames: &mut Vec<T>, budget: &mut Budget) -> Result<(), Diagnostic> {
    if frames.len() < frames.capacity() {
        return Ok(());
    }
    let old = frames.capacity().saturating_mul(size_of::<T>());
    let next = frames.capacity().saturating_mul(2).max(4);
    budget.reserve(next.saturating_mul(size_of::<T>()))?;
    frames
        .try_reserve_exact(next - frames.len())
        .map_err(|_| budget.allocation())?;
    budget.reserve((frames.capacity() - next).saturating_mul(size_of::<T>()))?;
    budget.release(old);
    Ok(())
}

#[cfg(test)]
pub(super) fn value<'a, 'm>(
    input: &Value<'a, 'm>,
    retained: usize,
    at: Span,
) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
    let mut budget = Budget::new::<Value<'a, 'm>>(retained, at)?;
    let output = copy_value(input, &mut budget)?;
    Ok(budget.finish(output))
}
#[cfg(test)]
pub(super) fn formal<'a, 'm>(
    function: TaskFunction<'a, 'm>,
    ordinal: usize,
    retained: usize,
    at: Span,
) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
    let mut budget = Budget::new::<Value<'a, 'm>>(retained, at)?;
    let output = build_formal_value(function, ordinal, &mut budget)?;
    Ok(budget.finish(output))
}
fn build_generic_facts<'a, 'm>(
    left: &GenericFacts<'a, 'm>,
    right: Option<&GenericFacts<'a, 'm>>,
    budget: &mut Budget,
) -> Result<GenericFacts<'a, 'm>, Diagnostic> {
    budget.tick(1)?;
    if right.is_some_and(|right| right.len() != left.len()) {
        return Err(formal_failure(budget.at));
    }
    let mut output = budget.vector(left.len())?;
    for (ordinal, left) in left.iter().enumerate() {
        budget.tick(1)?;
        let input = if let Some(right) = right {
            Input::Join(Some(left), &right[ordinal])
        } else {
            Input::Copy(left)
        };
        output.push(build_value(input, budget)?);
    }
    Ok(output)
}
#[cfg(test)]
pub(super) fn generic_facts<'a, 'm>(
    input: &GenericFacts<'a, 'm>,
    retained: usize,
    at: Span,
) -> Result<AdmittedTask<GenericFacts<'a, 'm>>, Diagnostic> {
    let mut budget = Budget::new::<GenericFacts<'a, 'm>>(retained, at)?;
    let output = build_generic_facts(input, None, &mut budget)?;
    Ok(budget.finish(output))
}
#[cfg(test)]
pub(super) fn join_generic_facts<'a, 'm>(
    left: &GenericFacts<'a, 'm>,
    right: &GenericFacts<'a, 'm>,
    retained: usize,
    at: Span,
) -> Result<AdmittedTask<GenericFacts<'a, 'm>>, Diagnostic> {
    let mut budget = Budget::new::<GenericFacts<'a, 'm>>(retained, at)?;
    let output = build_generic_facts(left, Some(right), &mut budget)?;
    Ok(budget.finish(output))
}
#[cfg(test)]
pub(super) fn equal_generic_facts(
    left: &GenericFacts<'_, '_>,
    right: &GenericFacts<'_, '_>,
    retained: usize,
    at: Span,
) -> Result<AdmittedTask<bool>, Diagnostic> {
    let mut budget = Budget::new::<bool>(retained, at)?;
    let output = equality::generic_facts(left, right, &mut budget)?;
    Ok(budget.finish(output))
}
#[cfg(test)]
pub(super) fn environment<'a, 'm>(
    input: &Environment<'a, 'm>,
    retained: usize,
    at: Span,
) -> Result<AdmittedTask<Environment<'a, 'm>>, Diagnostic> {
    let mut budget = Budget::new::<Environment<'a, 'm>>(retained, at)?;
    budget.tree::<usize, Value<'a, 'm>>(input.len())?;
    let mut output = Environment::new();
    for (&id, input) in input {
        budget.numeric_lookup(output.len())?;
        output.insert(id, copy_value(input, &mut budget)?);
    }
    Ok(budget.finish(output))
}
#[cfg(test)]
pub(super) fn store<'a, 'm>(
    input: &CellStore<'a, 'm>,
    retained: usize,
    at: Span,
) -> Result<AdmittedTask<CellStore<'a, 'm>>, Diagnostic> {
    let mut budget = Budget::new::<CellStore<'a, 'm>>(retained, at)?;
    budget.tree::<CellSite, CellState<'a, 'm>>(input.len())?;
    let mut output = CellStore::new();
    for (key, state) in input {
        let key = budget.site(key)?;
        let contents = copy_value(&state.contents, &mut budget)?;
        budget.site_lookup(output.len(), key.calls.len())?;
        output.insert(
            key,
            CellState {
                contents,
                multiple: state.multiple,
            },
        );
    }
    Ok(budget.finish(output))
}

#[cfg(test)]
pub(super) fn join_value<'a, 'm>(
    left: &Value<'a, 'm>,
    right: &Value<'a, 'm>,
    retained: usize,
    at: Span,
) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
    let mut budget = Budget::new::<Value<'a, 'm>>(retained, at)?;
    let output = build_value(Input::Join(Some(left), right), &mut budget)?;
    Ok(budget.finish(output))
}
#[cfg(test)]
pub(super) fn join_environment<'a, 'm>(
    left: &Environment<'a, 'm>,
    right: &Environment<'a, 'm>,
    retained: usize,
    at: Span,
) -> Result<AdmittedTask<Environment<'a, 'm>>, Diagnostic> {
    let mut budget = Budget::new::<Environment<'a, 'm>>(retained, at)?;
    let output = build_environment(left, right, &mut budget)?;
    Ok(budget.finish(output))
}
fn build_environment<'a, 'm>(
    left: &Environment<'a, 'm>,
    right: &Environment<'a, 'm>,
    budget: &mut Budget,
) -> Result<Environment<'a, 'm>, Diagnostic> {
    let mut cursor = merging::Map::new(Some(left), Some(right));
    let count = cursor.count(budget)?;
    budget.tree::<usize, Value<'a, 'm>>(count)?;
    let mut output = Environment::new();
    while let Some(entry) = cursor.next(budget)? {
        let value = build_value(Input::merged(entry.left, entry.right), budget)?;
        budget.numeric_lookup(output.len())?;
        output.insert(*entry.key, value);
    }
    Ok(output)
}
#[cfg(test)]
pub(super) fn join_store<'a, 'm>(
    left: &CellStore<'a, 'm>,
    right: &CellStore<'a, 'm>,
    retained: usize,
    at: Span,
) -> Result<AdmittedTask<CellStore<'a, 'm>>, Diagnostic> {
    let mut budget = Budget::new::<CellStore<'a, 'm>>(retained, at)?;
    let output = build_store(left, right, &mut budget)?;
    Ok(budget.finish(output))
}
fn build_store<'a, 'm>(
    left: &CellStore<'a, 'm>,
    right: &CellStore<'a, 'm>,
    budget: &mut Budget,
) -> Result<CellStore<'a, 'm>, Diagnostic> {
    let mut cursor = merging::Map::new(Some(left), Some(right));
    let count = cursor.count(budget)?;
    budget.tree::<CellSite, CellState<'a, 'm>>(count)?;
    let mut output = CellStore::new();
    while let Some(entry) = cursor.next(budget)? {
        let key = budget.site(entry.key)?;
        let contents = build_value(
            Input::merged(
                entry.left.map(|v| &v.contents),
                entry.right.map(|v| &v.contents),
            ),
            budget,
        )?;
        budget.site_lookup(output.len(), key.calls.len())?;
        output.insert(
            key,
            CellState {
                contents,
                multiple: entry.left.is_some_and(|v| v.multiple)
                    || entry.right.is_some_and(|v| v.multiple),
            },
        );
    }
    Ok(output)
}
#[cfg(test)]
pub(super) fn equal_value(
    left: &Value<'_, '_>,
    right: &Value<'_, '_>,
    retained: usize,
    at: Span,
) -> Result<AdmittedTask<bool>, Diagnostic> {
    let mut budget = Budget::new::<bool>(retained, at)?;
    let same = equality::value(left, right, &mut budget)?;
    Ok(budget.finish(same))
}
#[cfg(test)]
pub(super) fn equal_environment(
    left: &Environment<'_, '_>,
    right: &Environment<'_, '_>,
    retained: usize,
    at: Span,
) -> Result<AdmittedTask<bool>, Diagnostic> {
    let mut budget = Budget::new::<bool>(retained, at)?;
    let same = equality::environment(left, right, &mut budget)?;
    Ok(budget.finish(same))
}
#[cfg(test)]
pub(super) fn equal_store(
    left: &CellStore<'_, '_>,
    right: &CellStore<'_, '_>,
    retained: usize,
    at: Span,
) -> Result<AdmittedTask<bool>, Diagnostic> {
    let mut budget = Budget::new::<bool>(retained, at)?;
    let same = equality::store(left, right, &mut budget)?;
    Ok(budget.finish(same))
}

#[cfg(test)]
mod join_tests;
#[cfg(test)]
mod tests;
