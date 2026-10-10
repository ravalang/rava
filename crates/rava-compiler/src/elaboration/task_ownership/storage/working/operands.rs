//! Checked operands construct candidates beside their retained arena inputs.
use super::*;

// Extra query/assembly state stays live beside the arena Transaction and the
// complete iterative storage workspace. Accumulator replacement owns two inline
// Values until the old descendants drop; only their backing enters the Budget.
type OperandWorkspace<'input, 'a, 'm> = (
    [&'input Environment<'a, 'm>; 2],
    [&'input Value<'a, 'm>; 4],
    Option<&'input Value<'a, 'm>>,
    &'input str,
    btree_map::Iter<'input, usize, Value<'a, 'm>>,
    slice::Iter<'input, Value<'a, 'm>>,
    [Input<'input, 'a, 'm>; 2],
    [Value<'a, 'm>; 2],
    FormalSet<'a, 'm>,
    [usize; 9],
    bool,
    Result<Option<ScratchId>, Diagnostic>,
);
fn operand_workspace() -> usize {
    size_of::<OperandWorkspace<'_, '_, '_>>()
}

fn search_work(count: usize, comparison: usize) -> usize {
    1usize.saturating_add(
        crate::package::interface::admission::btree_comparisons(count).saturating_mul(comparison),
    )
}

#[cfg(test)]
fn full_bind<'a, 'm>(
    input: &Environment<'a, 'm>,
    binding: usize,
    assigned: &Value<'a, 'm>,
    budget: &mut Budget,
) -> Result<Environment<'a, 'm>, Diagnostic> {
    budget.tick(1)?;
    budget.tick(search_work(input.len(), 1))?;
    let count = input
        .len()
        .saturating_add(usize::from(!input.contains_key(&binding)));
    budget.tree::<usize, Value<'a, 'm>>(count)?;
    let mut output = Environment::new();
    let mut cursor = input.iter();
    loop {
        budget.tick(1)?;
        let Some((&id, value)) = cursor.next() else {
            break;
        };
        budget.tick(1)?;
        if id == binding {
            continue;
        }
        let value = copy_value(value, budget)?;
        budget.tick(search_work(output.len(), 1))?;
        output.insert(id, value);
    }
    let value = copy_value(assigned, budget)?;
    budget.tick(search_work(output.len(), 1))?;
    output.insert(binding, value);
    Ok(output)
}

struct BindInventory {
    dimensions: EnvironmentDimensions,
    backing: usize,
    teardown: usize,
}
struct BindInventoryFrame<'input, 'a, 'm> {
    fields: btree_map::Iter<'input, String, Value<'a, 'm>>,
    items: slice::Iter<'input, Value<'a, 'm>>,
    closures: slice::Iter<'input, Closure<'a, 'm>>,
    captures: Option<btree_map::Values<'input, usize, Value<'a, 'm>>>,
    generics: slice::Iter<'input, Value<'a, 'm>>,
}
impl<'input, 'a, 'm> BindInventoryFrame<'input, 'a, 'm> {
    fn new(value: &'input Value<'a, 'm>) -> Self {
        Self {
            fields: value.fields.iter(),
            items: value.items.iter(),
            closures: value.closures.iter(),
            captures: None,
            generics: [].iter(),
        }
    }
    fn next(
        &mut self,
        budget: &mut Budget,
        backing: &mut usize,
        teardown: &mut usize,
    ) -> Result<Option<&'input Value<'a, 'm>>, Diagnostic> {
        budget.tick(3)?;
        if let Some((name, value)) = self.fields.next() {
            budget.tick(1)?;
            *backing = backing.saturating_add(name.capacity());
            return Ok(Some(value));
        }
        if let Some(value) = self.items.next() {
            return Ok(Some(value));
        }
        loop {
            budget.tick(4)?;
            if let Some(captures) = &mut self.captures
                && let Some(value) = captures.next()
            {
                return Ok(Some(value));
            }
            if let Some(value) = self.generics.next() {
                return Ok(Some(value));
            }
            let Some(closure) = self.closures.next() else {
                return Ok(None);
            };
            budget.tick(5)?;
            *backing = backing
                .saturating_add(tree_bytes::<usize, Value<'a, 'm>>(closure.captures.len()))
                .saturating_add(closure.generic_facts.capacity() * size_of::<Value<'a, 'm>>());
            *teardown = teardown
                .saturating_add(5)
                .saturating_add(closure.captures.len())
                .saturating_add(closure.generic_facts.len());
            self.captures = Some(closure.captures.values());
            self.generics = closure.generic_facts.iter();
        }
    }
}

// Environment children are complete copies, including independently copied
// closure captures/generic ordinals. Only bind mutates their parent. Their exact
// capacity/tree receipt can therefore be released after an occupied child drops.
fn bind_inventory(input: &Value<'_, '_>, budget: &mut Budget) -> Result<BindInventory, Diagnostic> {
    let before = (budget.values, budget.sites);
    let mut backing = 0usize;
    let mut teardown = 0usize;
    let mut frames = Vec::new();
    let mut next = Some(input);
    loop {
        if let Some(value) = next.take() {
            budget.enter(frames.len())?;
            budget.tick(12usize.saturating_add(value.cells.len()))?;
            budget.sites = budget.sites.saturating_add(value.cells.len());
            if budget.sites > MAX_MATERIALIZED_TYPE_NODES {
                return Err(budget.failure(
                    "task capture cell sites",
                    MAX_MATERIALIZED_TYPE_NODES,
                    budget.sites,
                ));
            }
            backing = backing
                .saturating_add(tree_bytes::<FormalKey, ()>(value.formals.membership.len()))
                .saturating_add(
                    value.formals.encounter.capacity() * size_of::<FormalGeneric<'_, '_>>(),
                )
                .saturating_add(tree_bytes::<CellSite, ()>(value.cells.len()))
                .saturating_add(tree_bytes::<String, Value<'_, '_>>(value.fields.len()))
                .saturating_add(value.items.capacity() * size_of::<Value<'_, '_>>())
                .saturating_add(value.closures.capacity() * size_of::<Closure<'_, '_>>());
            teardown = teardown
                .saturating_add(8)
                .saturating_add(value.formals.encounter.len())
                .saturating_add(value.cells.len())
                .saturating_add(value.fields.len())
                .saturating_add(value.items.len())
                .saturating_add(value.closures.len());
            for site in &value.cells {
                budget.tick(2)?;
                backing = backing.saturating_add(site.calls.capacity() * size_of::<Site>());
                teardown = teardown.saturating_add(site.calls.len());
            }
            grow(&mut frames, budget)?;
            frames.push(BindInventoryFrame::new(value));
        }
        let Some(frame) = frames.last_mut() else {
            break;
        };
        if let Some(value) = frame.next(budget, &mut backing, &mut teardown)? {
            next = Some(value);
        } else {
            budget.tick(1)?;
            frames.pop();
        }
    }
    let scratch = frames.capacity() * size_of::<BindInventoryFrame<'_, '_, '_>>();
    drop(frames);
    budget.release(scratch);
    Ok(BindInventory {
        dimensions: EnvironmentDimensions {
            nodes: budget.values - before.0,
            sites: budget.sites - before.1,
        },
        backing,
        teardown,
    })
}

struct BindPlan<'a, 'm> {
    assigned: Value<'a, 'm>,
    dimensions: EnvironmentDimensions,
    old_backing: usize,
    tree_growth: usize,
    commit_work: usize,
}
type BindWorkspace<'input, 'a, 'm> = (
    BindPlan<'a, 'm>,
    AdmittedTask<BindPlan<'a, 'm>>,
    [BindInventory; 2],
    Option<BindInventory>,
    Result<BindInventory, Diagnostic>,
    [BindInventoryFrame<'input, 'a, 'm>; 2],
    Vec<BindInventoryFrame<'input, 'a, 'm>>,
    btree_map::Iter<'input, usize, Value<'a, 'm>>,
    std::collections::btree_set::Iter<'input, CellSite>,
    Option<&'input CellSite>,
    [Option<&'input Value<'a, 'm>>; 2],
    Result<Option<&'input Value<'a, 'm>>, Diagnostic>,
    btree_map::Entry<'input, usize, Value<'a, 'm>>,
    Option<Value<'a, 'm>>,
    Option<EnvironmentDimensions>,
    [usize; 12],
    Result<AdmittedTask<BindPlan<'a, 'm>>, Diagnostic>,
);

fn prepare_bind<'a, 'm>(
    input: &Environment<'a, 'm>,
    cached: Option<EnvironmentDimensions>,
    binding: usize,
    assigned: &Value<'a, 'm>,
    budget: &mut Budget,
) -> Result<BindPlan<'a, 'm>, Diagnostic> {
    budget.tick(2)?;
    budget.numeric_lookup(input.len())?;
    let old = input.get(&binding);
    let mut old_inventory = None;
    let totals = if let Some(cached) = cached {
        budget.tick(1)?;
        if let Some(old) = old {
            old_inventory = Some(bind_inventory(old, budget)?);
        }
        cached
    } else {
        let mut cursor = input.iter();
        loop {
            budget.tick(1)?;
            let Some((&id, value)) = cursor.next() else {
                break;
            };
            budget.tick(1)?;
            let inventory = bind_inventory(value, budget)?;
            if id == binding {
                old_inventory = Some(inventory);
            }
        }
        EnvironmentDimensions {
            nodes: budget.values,
            sites: budget.sites,
        }
    };
    let old_nodes = old_inventory.as_ref().map_or(0, |old| old.dimensions.nodes);
    let old_sites = old_inventory.as_ref().map_or(0, |old| old.dimensions.sites);
    budget.tick(4)?;
    budget.values = totals
        .nodes
        .checked_sub(old_nodes)
        .ok_or_else(|| failure(budget.at))?;
    budget.sites = totals
        .sites
        .checked_sub(old_sites)
        .ok_or_else(|| failure(budget.at))?;
    let assigned = copy_value(assigned, budget)?;
    let count = input.len().saturating_add(usize::from(old.is_none()));
    let tree_growth =
        tree_bytes::<usize, Value<'a, 'm>>(count) - tree_bytes::<usize, Value<'a, 'm>>(input.len());
    let mut insertion = 2usize;
    if old.is_none() {
        let mut height = 1usize;
        let mut minimum = 11usize;
        while input.len() >= minimum {
            budget.tick(3)?;
            height += 1;
            minimum = minimum.saturating_mul(6).saturating_add(5);
            if minimum == usize::MAX {
                break;
            }
        }
        // Pinned B=6 insertion can shift/split eleven key/value and twelve
        // edge slots at each level, then create a root. The complete map bound
        // already includes that split storage; this admits its actual work.
        insertion = 64usize.saturating_mul(height).saturating_add(32);
    }
    Ok(BindPlan {
        assigned,
        dimensions: EnvironmentDimensions {
            nodes: budget.values,
            sites: budget.sites,
        },
        old_backing: old_inventory.as_ref().map_or(0, |old| old.backing),
        tree_growth,
        commit_work: search_work(input.len(), 1)
            .saturating_add(insertion)
            .saturating_add(old_inventory.map_or(0, |old| old.teardown)),
    })
}

fn project<'a, 'm>(
    input: &Value<'a, 'm>,
    field: &str,
    budget: &mut Budget,
) -> Result<Value<'a, 'm>, Diagnostic> {
    budget.tick(2)?;
    // Each borrowed string comparison inspects at most the query's byte length,
    // plus scalar length order, irrespective of the stored name's length.
    let comparison = field.len().saturating_mul(2).saturating_add(1);
    budget.tick(search_work(input.fields.len(), comparison))?;
    let selected = input.fields.get(field);
    build_value(
        Input::Project {
            selected,
            parent: input,
        },
        budget,
    )
}

fn element<'a, 'm>(
    input: &Value<'a, 'm>,
    budget: &mut Budget,
) -> Result<Value<'a, 'm>, Diagnostic> {
    let before = budget.used;
    let mut value = build_value(
        Input::Project {
            selected: None,
            parent: input,
        },
        budget,
    )?;
    let mut backing = budget.used - before;
    let mut cursor = input.items.iter();
    loop {
        budget.tick(1)?;
        let Some(item) = cursor.next() else {
            break;
        };
        let before = budget.used;
        let next = build_value(Input::Join(Some(&value), item), budget)?;
        let next_backing = budget.used - before;
        let old = std::mem::replace(&mut value, next);
        drop(old);
        budget.release(backing);
        backing = next_backing;
    }
    Ok(value)
}

impl<'a, 'm> TransferScratch<'a, 'm> {
    pub(in crate::elaboration::task_ownership) fn bind(
        &mut self,
        environment: ScratchId,
        binding: usize,
        assigned: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<(), Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(operand_workspace())?;
            tx.reserve(size_of::<BindWorkspace<'_, '_, '_>>())?;
            tx.tick(6)?;
            let input = this.environment(environment, at)?;
            let assigned = this.value(assigned, at)?;
            let cached = this.slots[environment.index].environment_dimensions;
            let live = tx.base + tx.staged;
            let candidate = tx.session.run(live, at, |budget| {
                prepare_bind(input, cached, binding, assigned, budget)
            })?;
            tx.peak = tx
                .peak
                .max(live.saturating_add(candidate.peak_metadata_bytes()));
            tx.reserve(candidate.metadata_bytes())?;
            tx.reserve(candidate.value().tree_growth)?;
            tx.tick(8usize.saturating_add(candidate.value().commit_work))?;
            let added = candidate
                .backing_bytes()
                .saturating_add(candidate.value().tree_growth);
            let BindPlan {
                assigned,
                dimensions,
                old_backing,
                ..
            } = candidate.value;
            let slot = &mut this.slots[environment.index];
            let owner = slot.owner.as_mut().expect("validated Environment owner");
            let Owner::Environment(value) = &mut owner.value else {
                unreachable!("validated Environment owner")
            };
            let old = value.insert(binding, assigned);
            drop(old);
            // Complete Environment copies and every delta assignment own fresh
            // descendants. Release the inventoried old child only after drop;
            // retained other children and monotone root-tree backing stay owned.
            owner.metadata_bytes = owner.metadata_bytes - old_backing + added;
            owner.peak_metadata_bytes = owner
                .peak_metadata_bytes
                .max(owner.metadata_bytes)
                .max(tx.peak - tx.base);
            slot.environment_dimensions = Some(dimensions);
            this.retained = this.retained - old_backing + added;
            Ok(())
        })
    }

    pub(in crate::elaboration::task_ownership) fn copy_binding(
        &mut self,
        environment: ScratchId,
        binding: usize,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<Option<ScratchId>, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(operand_workspace())?;
            tx.tick(3)?;
            let input = this.environment(environment, at)?;
            tx.tick(1)?;
            tx.tick(search_work(input.len(), 1))?;
            let Some(value) = input.get(&binding) else {
                return Ok(None);
            };
            let candidate = tx.candidate(|budget| copy_value(value, budget).map(Owner::Value))?;
            this.publish(candidate, tx).map(Some)
        })
    }

    pub(in crate::elaboration::task_ownership) fn project(
        &mut self,
        value: ScratchId,
        field: &str,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(operand_workspace())?;
            tx.tick(3)?;
            let input = this.value(value, at)?;
            let candidate =
                tx.candidate(|budget| project(input, field, budget).map(Owner::Value))?;
            this.publish(candidate, tx)
        })
    }

    pub(in crate::elaboration::task_ownership) fn project_binding(
        &mut self,
        environment: ScratchId,
        binding: usize,
        field: &str,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<Option<ScratchId>, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(operand_workspace())?;
            tx.tick(3)?;
            let input = this.environment(environment, at)?;
            tx.tick(1)?;
            tx.tick(search_work(input.len(), 1))?;
            let Some(value) = input.get(&binding) else {
                return Ok(None);
            };
            let candidate =
                tx.candidate(|budget| project(value, field, budget).map(Owner::Value))?;
            this.publish(candidate, tx).map(Some)
        })
    }

    pub(in crate::elaboration::task_ownership) fn element(
        &mut self,
        value: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(operand_workspace())?;
            tx.tick(3)?;
            let input = this.value(value, at)?;
            let candidate = tx.candidate(|budget| element(input, budget).map(Owner::Value))?;
            this.publish(candidate, tx)
        })
    }
}

#[cfg(test)]
mod tests;
