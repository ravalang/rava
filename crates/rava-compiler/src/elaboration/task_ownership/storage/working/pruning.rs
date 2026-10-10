//! Admitted postorder removal retains the original owner's backing high-water.
use super::*;

#[derive(Clone, Copy)]
enum Edge {
    Field(usize),
    Item(usize),
    Capture(usize, usize),
    Generic(usize, usize),
}
impl Edge {
    fn work(self) -> usize {
        match self {
            Self::Field(index) => index.saturating_add(3),
            Self::Item(_) | Self::Generic(..) => 3,
            Self::Capture(_, index) => index.saturating_add(4),
        }
    }
}
struct Step {
    path: Vec<Edge>,
}
struct Plan {
    steps: Vec<Step>,
    commit_work: usize,
}
struct PruneFrame<'input, 'a, 'm> {
    value: &'input Value<'a, 'm>,
    field: usize,
    fields: btree_map::Values<'input, String, Value<'a, 'm>>,
    item: usize,
    closure: usize,
    capture: usize,
    captures: Option<btree_map::Values<'input, usize, Value<'a, 'm>>>,
    generic: usize,
    phase: u8,
    kept_fields: usize,
    kept_items: usize,
    removed: usize,
    destination: Option<Edge>,
}
impl<'input, 'a, 'm> PruneFrame<'input, 'a, 'm> {
    fn new(value: &'input Value<'a, 'm>, destination: Option<Edge>) -> Self {
        Self {
            value,
            field: 0,
            fields: value.fields.values(),
            item: 0,
            closure: 0,
            capture: 0,
            captures: None,
            generic: 0,
            phase: 0,
            kept_fields: 0,
            kept_items: 0,
            removed: 0,
            destination,
        }
    }
    fn next(
        &mut self,
        budget: &mut Budget,
    ) -> Result<Option<(Edge, &'input Value<'a, 'm>)>, Diagnostic> {
        loop {
            budget.tick(3)?;
            match self.phase {
                0 if self.field < self.value.fields.len() => {
                    let edge = Edge::Field(self.field);
                    budget.tick(3)?;
                    let child = self.fields.next().expect("prune field");
                    self.field += 1;
                    return Ok(Some((edge, child)));
                }
                0 => self.phase = 1,
                1 if self.item < self.value.items.len() => {
                    let edge = Edge::Item(self.item);
                    budget.tick(edge.work())?;
                    let child = &self.value.items[self.item];
                    self.item += 1;
                    return Ok(Some((edge, child)));
                }
                1 => self.phase = 2,
                2 if self.closure < self.value.closures.len() => {
                    budget.tick(3)?;
                    let closure = &self.value.closures[self.closure];
                    if self.captures.is_none() {
                        budget.tick(2)?;
                        self.captures = Some(closure.captures.values());
                    }
                    if self.capture < closure.captures.len() {
                        let edge = Edge::Capture(self.closure, self.capture);
                        budget.tick(4)?;
                        let child = self
                            .captures
                            .as_mut()
                            .expect("prune capture iterator")
                            .next()
                            .expect("prune capture");
                        self.capture += 1;
                        return Ok(Some((edge, child)));
                    }
                    if self.generic < closure.generic_facts.len() {
                        let edge = Edge::Generic(self.closure, self.generic);
                        budget.tick(edge.work())?;
                        let child = &closure.generic_facts[self.generic];
                        self.generic += 1;
                        return Ok(Some((edge, child)));
                    }
                    self.closure += 1;
                    self.capture = 0;
                    self.captures = None;
                    self.generic = 0;
                }
                _ => return Ok(None),
            }
        }
    }
    fn child(&mut self, edge: Edge, empty: bool) {
        match edge {
            Edge::Field(_) => self.kept_fields += usize::from(!empty),
            Edge::Item(_) => self.kept_items += usize::from(!empty),
            Edge::Capture(..) => {}
            // Generic ordinals remain even when their fact is scalar.
            Edge::Generic(..) => return,
        }
        self.removed += usize::from(empty);
    }
}

fn prepare<'a, 'm>(input: &Value<'a, 'm>, budget: &mut Budget) -> Result<Plan, Diagnostic> {
    let mut frames = Vec::new();
    let mut path = Vec::new();
    let mut plan = Plan {
        steps: Vec::new(),
        commit_work: 0,
    };
    budget.enter(0)?;
    grow(&mut frames, budget)?;
    frames.push(PruneFrame::new(input, None));
    loop {
        let next = frames.last_mut().expect("prune root").next(budget)?;
        if let Some((edge, child)) = next {
            budget.enter(frames.len())?;
            grow(&mut path, budget)?;
            budget.tick(2)?;
            path.push(edge);
            grow(&mut frames, budget)?;
            frames.push(PruneFrame::new(child, Some(edge)));
            continue;
        }
        budget.tick(8)?;
        let frame = frames.pop().expect("completed prune value");
        let empty = !frame.value.local
            && frame.value.formals.empty()
            && frame.value.cells.is_empty()
            && frame.kept_fields == 0
            && frame.kept_items == 0
            && frame.value.closures.is_empty();
        if frame.removed != 0 {
            grow(&mut plan.steps, budget)?;
            let mut owned_path = budget.vector(path.len())?;
            budget.tick(
                path.len()
                    .saturating_mul(size_of::<Edge>().div_ceil(size_of::<usize>())),
            )?;
            owned_path.extend_from_slice(&path);
            budget.tick(2)?;
            plan.steps.push(Step { path: owned_path });
            let mut visit = 8usize
                .saturating_add(frame.value.fields.len().saturating_mul(8))
                .saturating_add(frame.value.items.len().saturating_mul(8))
                .saturating_add(frame.value.closures.len().saturating_mul(4));
            let mut maximum_map = frame.value.fields.len().max(frame.value.items.len());
            for closure in &frame.value.closures {
                budget.tick(2)?;
                visit = visit.saturating_add(closure.captures.len().saturating_mul(8));
                maximum_map = maximum_map.max(closure.captures.len());
            }
            // Retain's cursor removals, rebalancing/control and empty-map drop
            // compare no names and are admitted before touching the old owner.
            visit = visit.saturating_add(frame.removed.saturating_mul(
                10 + 4 * crate::package::interface::admission::btree_comparisons(maximum_map),
            ));
            for edge in &path {
                budget.tick(1)?;
                visit = visit.saturating_add(edge.work());
            }
            plan.commit_work = plan.commit_work.saturating_add(visit);
        }
        let Some(parent) = frames.last_mut() else {
            let bytes = frames.capacity() * size_of::<PruneFrame<'_, '_, '_>>()
                + path.capacity() * size_of::<Edge>();
            drop(frames);
            drop(path);
            budget.release(bytes);
            return Ok(plan);
        };
        budget.tick(3)?;
        parent.child(frame.destination.expect("child prune destination"), empty);
        path.pop();
    }
}

fn selected<'input, 'a, 'm>(
    mut value: &'input mut Value<'a, 'm>,
    path: &[Edge],
) -> &'input mut Value<'a, 'm> {
    for edge in path {
        value = match *edge {
            Edge::Field(index) => value
                .fields
                .values_mut()
                .nth(index)
                .expect("admitted prune field"),
            Edge::Item(index) => &mut value.items[index],
            Edge::Capture(closure, index) => value.closures[closure]
                .captures
                .values_mut()
                .nth(index)
                .expect("admitted prune capture"),
            Edge::Generic(closure, index) => &mut value.closures[closure].generic_facts[index],
        };
    }
    value
}
fn commit(value: &mut Value<'_, '_>, plan: &Plan) {
    for step in &plan.steps {
        let value = selected(value, &step.path);
        value.fields.retain(|_, child| !child.empty());
        if value.fields.is_empty() {
            // A retained empty root leaf otherwise remains an allocation.
            value.fields = BTreeMap::new();
        }
        value.items.retain(|child| !child.empty());
        for closure in &mut value.closures {
            closure.captures.retain(|_, child| !child.empty());
            if closure.captures.is_empty() {
                closure.captures = Environment::new();
            }
        }
    }
}
impl<'a, 'm> TransferScratch<'a, 'm> {
    pub(in crate::elaboration::task_ownership) fn prune(
        &mut self,
        id: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<(), Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(
                size_of::<[PruneFrame<'_, '_, '_>; 2]>()
                    + size_of::<Vec<PruneFrame<'_, '_, '_>>>()
                    + size_of::<Plan>()
                    + size_of::<Step>()
                    + size_of::<Vec<Edge>>()
                    + size_of::<[Edge; 2]>()
                    + size_of::<[usize; 8]>()
                    + size_of::<[bool; 2]>()
                    + size_of::<Option<(Edge, &Value<'_, '_>)>>()
                    + size_of::<btree_map::Values<'_, String, Value<'_, '_>>>()
                    + size_of::<btree_map::ValuesMut<'_, String, Value<'_, '_>>>()
                    + size_of::<btree_map::Values<'_, usize, Value<'_, '_>>>()
                    + size_of::<btree_map::ValuesMut<'_, usize, Value<'_, '_>>>()
                    + size_of::<slice::Iter<'_, Step>>()
                    + size_of::<slice::Iter<'_, Edge>>()
                    + size_of::<slice::Iter<'_, Closure<'_, '_>>>()
                    + size_of::<Result<AdmittedTask<Plan>, Diagnostic>>(),
            )?;
            tx.tick(3)?;
            let input = this.value(id, at)?;
            let plan = tx
                .session
                .run(tx.base + tx.staged, at, |budget| prepare(input, budget))?;
            tx.reserve(plan.metadata_bytes())?;
            tx.tick(4usize.saturating_add(plan.value().commit_work))?;
            let owner = this.slots[id.index]
                .owner
                .as_mut()
                .expect("admitted prune owner");
            let Owner::Value(value) = &mut owner.value else {
                unreachable!("admitted prune Value")
            };
            commit(value, plan.value());
            // Containers and surviving descendants keep their original receipt.
            // Replacement/teardown releases that conservative high-water.
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
