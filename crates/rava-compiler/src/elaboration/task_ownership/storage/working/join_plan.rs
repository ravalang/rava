//! Directional record deltas retain unchanged descendants in their original slot.
use super::*;

struct Plan<'a, 'm> {
    fields: BTreeMap<String, Value<'a, 'm>>,
    count: usize,
    grew: bool,
    commit_work: usize,
}

struct InventoryFrame<'input, 'a, 'm> {
    fields: btree_map::Values<'input, String, Value<'a, 'm>>,
    items: slice::Iter<'input, Value<'a, 'm>>,
    closures: slice::Iter<'input, Closure<'a, 'm>>,
    captures: Option<btree_map::Values<'input, usize, Value<'a, 'm>>>,
    generics: slice::Iter<'input, Value<'a, 'm>>,
}
impl<'input, 'a, 'm> InventoryFrame<'input, 'a, 'm> {
    fn new(value: &'input Value<'a, 'm>) -> Self {
        Self {
            fields: value.fields.values(),
            items: value.items.iter(),
            closures: value.closures.iter(),
            captures: None,
            generics: [].iter(),
        }
    }
    fn next(&mut self, budget: &mut Budget) -> Result<Option<&'input Value<'a, 'm>>, Diagnostic> {
        budget.tick(3)?;
        if let Some(value) = self.fields.next() {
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
            budget.tick(3)?;
            self.captures = Some(closure.captures.values());
            self.generics = closure.generic_facts.iter();
        }
    }
}

// A retained child contributes its complete logical inventory even though its
// allocations stay in place. A replaced child's same walk prepares teardown
// work, without counting it a second time in the resulting Value inventory.
fn inventory<const RETAINED: bool>(
    value: &Value<'_, '_>,
    budget: &mut Budget,
) -> Result<usize, Diagnostic> {
    let mut frames = Vec::new();
    let mut next = Some(value);
    let mut teardown = 0usize;
    loop {
        if let Some(value) = next.take() {
            if RETAINED {
                budget.enter(1 + frames.len())?;
            }
            budget.tick(8 + value.cells.len())?;
            if RETAINED {
                budget.sites = budget.sites.saturating_add(value.cells.len());
                if budget.sites > MAX_MATERIALIZED_TYPE_NODES {
                    return Err(budget.failure(
                        "task capture cell sites",
                        MAX_MATERIALIZED_TYPE_NODES,
                        budget.sites,
                    ));
                }
            }
            teardown = teardown
                .saturating_add(8)
                .saturating_add(value.formals.encounter.len())
                .saturating_add(value.cells.len())
                .saturating_add(value.fields.len())
                .saturating_add(value.items.len())
                .saturating_add(value.closures.len());
            for site in &value.cells {
                budget.tick(1)?;
                teardown = teardown.saturating_add(site.calls.len());
            }
            grow(&mut frames, budget)?;
            frames.push(InventoryFrame::new(value));
        }
        let Some(frame) = frames.last_mut() else {
            break;
        };
        if let Some(value) = frame.next(budget)? {
            next = Some(value);
        } else {
            frames.pop();
        }
    }
    let bytes = frames.capacity() * size_of::<InventoryFrame<'_, '_, '_>>();
    drop(frames);
    budget.release(bytes);
    Ok(teardown)
}

fn record(value: &Value<'_, '_>) -> bool {
    !value.local
        && value.formals.empty()
        && value.cells.is_empty()
        && value.items.is_empty()
        && value.closures.is_empty()
}

fn append_work(
    left: usize,
    delta: usize,
    count: usize,
    name_bytes: usize,
    budget: &mut Budget,
) -> Result<usize, Diagnostic> {
    budget.tick(5)?;
    if delta == 0 || left == 0 {
        // Empty other returns; empty self swaps the complete tree owners.
        return Ok(6);
    }
    let mut levels = 1usize;
    let mut minimum = 11usize;
    while count >= minimum {
        budget.tick(3)?;
        levels += 1;
        minimum = minimum.saturating_mul(6).saturating_add(5);
        if minimum == usize::MAX {
            break;
        }
    }
    // Rust 1.96 append delegates to merge: one lower_bound_mut search,
    // followed by a cursor that advances through each original/other entry.
    // Each changed entry may remove/rebalance and insert/split along the full
    // tree height. The move allowance covers eleven key/value and twelve edge
    // slots per level, cursor/header control, and replacement key teardown.
    let comparison = 1usize.saturating_add(2 * name_bytes);
    let initial =
        crate::package::interface::admission::btree_comparisons(left).saturating_mul(comparison);
    let linear = left
        .saturating_add(delta)
        .saturating_add(1)
        .saturating_mul(comparison.saturating_add(6));
    let mutation = delta.saturating_mul(64usize.saturating_mul(levels).saturating_add(32));
    Ok(8usize
        .saturating_add(initial)
        .saturating_add(linear)
        .saturating_add(mutation))
}

fn prepare<'a, 'm>(
    left: &Value<'a, 'm>,
    right: &Value<'a, 'm>,
    budget: &mut Budget,
) -> Result<Plan<'a, 'm>, Diagnostic> {
    budget.enter(0)?;
    budget.tick(5)?;
    let mut plan = Plan {
        fields: BTreeMap::new(),
        count: left.fields.len(),
        grew: false,
        commit_work: 0,
    };
    let mut names = 0usize;
    let mut cursor = merging::Map::new(Some(&left.fields), Some(&right.fields));
    while let Some(entry) = cursor.next(budget)? {
        budget.tick(4)?;
        names = names.max(entry.key.len());
        let Some(right) = entry.right else {
            inventory::<true>(entry.left.expect("retained left field"), budget)?;
            continue;
        };
        if let Some(left) = entry.left
            && equality::exact_value(left, right, budget)?
        {
            inventory::<true>(left, budget)?;
            continue;
        }
        let before = budget.used;
        let (candidate, _) = build_value_inner::<false>(Input::Join(entry.left, right), 1, budget)?;
        let backing = budget.used - before;
        if let Some(left) = entry.left {
            // Ordered right/left inequality only selects a candidate. The
            // directional result may still equal left (subset facts or reversed
            // formal encounters), in which case this join reaches a fixed point.
            if equality::exact_value(left, &candidate, budget)? {
                drop(candidate);
                budget.release(backing);
                continue;
            }
            plan.grew |= !equality::value(left, &candidate, budget)?;
            plan.commit_work = plan
                .commit_work
                .saturating_add(inventory::<false>(left, budget)?);
        } else {
            plan.count = plan.count.saturating_add(1);
            plan.grew = true;
        }
        let previous = tree_bytes::<String, Value<'a, 'm>>(plan.fields.len());
        let replacement = tree_bytes::<String, Value<'a, 'm>>(plan.fields.len() + 1);
        budget.reserve(replacement - previous)?;
        let key = budget.text(entry.key)?;
        budget.string_lookup(plan.fields.len(), key.len())?;
        plan.fields.insert(key, candidate);
    }
    plan.commit_work = plan.commit_work.saturating_add(append_work(
        left.fields.len(),
        plan.fields.len(),
        plan.count,
        names,
        budget,
    )?);
    Ok(plan)
}

type JoinWorkspace<'input, 'a, 'm> = (
    Plan<'a, 'm>,
    AdmittedTask<Plan<'a, 'm>>,
    [Value<'a, 'm>; 3],
    String,
    [Option<&'input Value<'a, 'm>>; 3],
    merging::Map<'input, String, Value<'a, 'm>>,
    merging::Entry<'input, String, Value<'a, 'm>>,
    [btree_map::Iter<'input, String, Value<'a, 'm>>; 2],
    btree_map::IntoIter<String, Value<'a, 'm>>,
    BTreeMap<String, Value<'a, 'm>>,
    // The pinned private CursorMut has an optional node/edge handle and three
    // owner pointers. Eight words cover that cursor beside stable IntoIter.
    [usize; 8],
    [usize; 12],
    [bool; 4],
    [InventoryFrame<'input, 'a, 'm>; 2],
    Vec<InventoryFrame<'input, 'a, 'm>>,
    Option<&'input Value<'a, 'm>>,
    Result<AdmittedTask<Plan<'a, 'm>>, Diagnostic>,
    Result<AdmittedTask<bool>, Diagnostic>,
    Result<bool, Diagnostic>,
);

impl<'a, 'm> TransferScratch<'a, 'm> {
    // This consuming target adapter is separate from join(), which always
    // publishes a new independent ID. The right owner is never consumed here.
    pub(in crate::elaboration::task_ownership) fn join_value_in_place(
        &mut self,
        target: ScratchId,
        right: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<bool, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(size_of::<JoinWorkspace<'_, '_, '_>>())?;
            tx.tick(9)?;
            let left = this.value(target, at)?;
            let right_value = this.value(right, at)?;
            if target == right {
                return Ok(false);
            }
            tx.tick(14)?;
            if !record(left) || !record(right_value) {
                let candidate = tx.candidate(|budget| {
                    build_value(Input::Join(Some(left), right_value), budget).map(Owner::Value)
                })?;
                let Owner::Value(value) = candidate.value() else {
                    unreachable!("prepared Value join")
                };
                let grew = {
                    let growth = tx.session.run(tx.base + tx.staged, at, |budget| {
                        equality::value(left, value, budget).map(|equal| !equal)
                    })?;
                    *growth.value()
                };
                this.replace_inner(target, candidate, tx)?;
                return Ok(grew);
            }
            let plan = tx.session.run(tx.base + tx.staged, at, |budget| {
                prepare(left, right_value, budget)
            })?;
            tx.reserve(plan.metadata_bytes())?;
            if plan.value().fields.is_empty() {
                return Ok(false);
            }
            let tree = tree_bytes::<String, Value<'a, 'm>>(plan.value().count);
            tx.reserve(tree)?;
            tx.tick(6usize.saturating_add(plan.value().commit_work))?;
            let added = plan.backing_bytes().saturating_add(tree);
            let Plan {
                mut fields, grew, ..
            } = plan.value;
            let owner = this.slots[target.index]
                .owner
                .as_mut()
                .expect("validated live Value owner");
            let Owner::Value(value) = &mut owner.value else {
                unreachable!("validated Value owner")
            };
            value.fields.append(&mut fields);
            // Keep the original complete backing high-water and add the delta
            // and target-growth bounds. Append may reuse/drop tree nodes or old
            // descendants, whose per-child historical receipts are deliberately
            // retained until full replacement/teardown. Moves keep live backing
            // counted; no guessed subtraction follows an allocated-empty tree.
            owner.metadata_bytes += added;
            owner.peak_metadata_bytes = owner
                .peak_metadata_bytes
                .max(owner.metadata_bytes)
                .max(tx.peak - tx.base);
            this.retained += added;
            Ok(grew)
        })
    }
}

#[cfg(test)]
mod tests;
