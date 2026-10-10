//! Body mutations prepare complete candidates before committing arena owners.
use super::*;

fn body_workspace() -> usize {
    size_of::<[ScratchId; 6]>()
        + size_of::<[Value<'_, '_>; 2]>()
        + size_of::<Closure<'_, '_>>()
        + size_of::<CellSite>()
        + size_of::<CellState<'_, '_>>()
        + size_of::<[Option<&Value<'_, '_>>; 3]>()
        + size_of::<btree_map::Iter<'_, CellSite, CellState<'_, '_>>>()
        + size_of::<Result<ScratchId, Diagnostic>>()
}
fn site_work(site: &CellSite, count: usize) -> usize {
    crate::package::interface::admission::btree_comparisons(count)
        .saturating_mul(10 + 4 * site.calls.len())
        .saturating_add(1)
}
fn cell_store<'a, 'm>(
    input: &CellStore<'a, 'm>,
    allocation: Option<(&CellSite, &Value<'a, 'm>, bool)>,
    write: Option<(&Value<'a, 'm>, &Value<'a, 'm>)>,
    budget: &mut Budget,
) -> Result<CellStore<'a, 'm>, Diagnostic> {
    let added = if let Some((site, _, _)) = allocation {
        budget.tick(site_work(site, input.len()))?;
        usize::from(!input.contains_key(site))
    } else {
        0
    };
    if let Some((handles, _)) = write {
        for site in &handles.cells {
            budget.tick(site_work(site, input.len()))?;
            if !input.contains_key(site) {
                return Err(interface_concepts::reference_failure(
                    "task Cell state",
                    "Every actual Cell handle needs its existing admitted state.",
                    budget.at,
                ));
            }
        }
    }
    budget.tree::<CellSite, CellState<'a, 'm>>(input.len() + added)?;
    let mut output = CellStore::new();
    for (site, state) in input {
        budget.tick(1)?;
        let mut multiple = state.multiple;
        if let Some((created, _, _)) = allocation {
            budget.tick(10 + 4 * created.calls.len().max(site.calls.len()))?;
        }
        let contents = if let Some((created, contents, repeated)) = allocation
            && created == site
        {
            multiple |= repeated;
            build_value(Input::Join(Some(&state.contents), contents), budget)?
        } else if let Some((handles, contents)) = write {
            budget.tick(site_work(site, handles.cells.len()))?;
            if handles.cells.contains(site) {
                let strong = handles.cells.len() == 1 && handles.formals.empty() && !state.multiple;
                if strong {
                    copy_value(contents, budget)?
                } else {
                    build_value(Input::Join(Some(&state.contents), contents), budget)?
                }
            } else {
                copy_value(&state.contents, budget)?
            }
        } else {
            copy_value(&state.contents, budget)?
        };
        let key = budget.site(site)?;
        budget.tick(site_work(&key, output.len()))?;
        output.insert(key, CellState { contents, multiple });
    }
    if let Some((site, contents, repeated)) = allocation
        && added == 1
    {
        let contents = copy_value(contents, budget)?;
        let key = budget.site(site)?;
        budget.tick(site_work(&key, output.len()))?;
        output.insert(
            key,
            CellState {
                contents,
                multiple: repeated,
            },
        );
    }
    Ok(output)
}
impl<'a, 'm> TransferScratch<'a, 'm> {
    pub(in crate::elaboration::task_ownership) fn aggregate_operands<'field, Field>(
        &mut self,
        operands: &[ScratchId],
        field: Field,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic>
    where
        Field: Fn(usize) -> Option<&'field str>,
    {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(
                body_workspace()
                    + size_of::<Field>()
                    + size_of::<&[ScratchId]>()
                    + size_of::<std::iter::Enumerate<std::slice::Iter<'_, ScratchId>>>()
                    + size_of::<Option<(usize, &ScratchId)>>()
                    + size_of::<Option<&str>>()
                    + size_of::<[usize; 2]>(),
            )?;
            tx.tick(3)?;
            let candidate = tx.candidate(|budget| {
                building::value(budget, |builder| {
                    let mut root = builder.empty(0)?;
                    let mut operands = operands.iter().enumerate();
                    loop {
                        // Pay the terminal iterator advance as well as each
                        // yielded index/reference before inspecting the next ID.
                        builder.charge(2)?;
                        let Some((index, child)) = operands.next() else {
                            break;
                        };
                        // Six steps cover the typed slot/generation/payload
                        // read. Four cover the private Kind/name callback's
                        // dispatch, Record header/index or Pair test, and result.
                        builder.charge(10)?;
                        let mut child = Some(builder.copy(this.value(*child, at)?, 1)?);
                        if let Some(field) = field(index) {
                            builder.field(&mut root, field, &mut child)?;
                        } else {
                            builder.item(&mut root, &mut child)?;
                        }
                    }
                    builder.complete_value(root)
                })
                .map(Owner::Value)
            })?;
            this.publish(candidate, tx)
        })
    }
    pub(in crate::elaboration::task_ownership) fn aggregate(
        &mut self,
        parent: ScratchId,
        child: ScratchId,
        field: Option<&str>,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<(), Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(body_workspace())?;
            tx.tick(6)?;
            let parent_value = this.value(parent, at)?;
            let child_value = this.value(child, at)?;
            let candidate = tx.candidate(|budget| {
                building::value(budget, |b| {
                    let mut root = b.copy(parent_value, 0)?;
                    let mut child = Some(b.copy(child_value, 1)?);
                    if let Some(field) = field {
                        b.field(&mut root, field, &mut child)?;
                    } else {
                        b.item(&mut root, &mut child)?;
                    }
                    b.complete_value(root)
                })
                .map(Owner::Value)
            })?;
            this.replace_inner(parent, candidate, tx)
        })
    }
    pub(in crate::elaboration::task_ownership) fn closure(
        &mut self,
        function: TaskFunction<'a, 'm>,
        captures: ScratchId,
        generics: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(body_workspace())?;
            tx.tick(6)?;
            let captures = this.environment(captures, at)?;
            let generics = this.generics(generics, at)?;
            if generics.len() != function.body().signature.rigids.len() {
                return Err(failure(at));
            }
            let candidate = tx.candidate(|budget| {
                budget.enter(0)?;
                let mut closures = budget.vector(1)?;
                let captures = build_environment(captures, &Environment::new(), budget)?;
                let generic_facts = build_generic_facts(generics, None, budget)?;
                budget.tick(3)?;
                closures.push(Closure {
                    function,
                    captures,
                    generic_facts,
                });
                Ok(Owner::Value(Value {
                    closures,
                    ..Value::default()
                }))
            })?;
            this.publish(candidate, tx)
        })
    }
    // Exact borrowed inputs keep caller, result and receipt ownership explicit.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::elaboration::task_ownership) fn create_cell(
        &mut self,
        store: ScratchId,
        contents: ScratchId,
        site: &CellSite,
        repeated: bool,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(body_workspace())?;
            tx.tick(6)?;
            let state = this.store(store, at)?;
            let contents = this.value(contents, at)?;
            let next_store = tx.candidate(|budget| {
                cell_store(state, Some((site, contents, repeated)), None, budget).map(Owner::Store)
            })?;
            let handle = tx.candidate(|budget| {
                budget.enter(0)?;
                budget.tree::<CellSite, ()>(1)?;
                let site = budget.site(site)?;
                let mut cells = BTreeSet::new();
                cells.insert(site);
                Ok(Owner::Value(Value {
                    local: true,
                    cells,
                    ..Value::default()
                }))
            })?;
            let placement = this.placement(tx)?;
            tx.tick(4)?;
            this.commit_replace(store, next_store);
            Ok(this.commit(handle, placement))
        })
    }
    pub(in crate::elaboration::task_ownership) fn write_cell(
        &mut self,
        store: ScratchId,
        handles: ScratchId,
        contents: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<(), Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(body_workspace())?;
            tx.tick(9)?;
            let state = this.store(store, at)?;
            let handles = this.value(handles, at)?;
            let contents = this.value(contents, at)?;
            let candidate = tx.candidate(|budget| {
                cell_store(state, None, Some((handles, contents)), budget).map(Owner::Store)
            })?;
            this.replace_inner(store, candidate, tx)
        })
    }
    pub(in crate::elaboration::task_ownership) fn read_cell(
        &mut self,
        store: ScratchId,
        handles: ScratchId,
        fallback: ScratchId,
        external: usize,
        at: Span,
        session: &mut Session<'_>,
    ) -> Result<ScratchId, Diagnostic> {
        self.transact(external, at, session, |this, tx| {
            tx.reserve(body_workspace())?;
            tx.tick(9)?;
            let state = this.store(store, at)?;
            let handles = this.value(handles, at)?;
            let fallback = this.value(fallback, at)?;
            let candidate = tx.candidate(|budget| {
                let before = budget.used;
                let mut value = copy_value(fallback, budget)?;
                let mut backing = budget.used - before;
                for site in &handles.cells {
                    budget.tick(site_work(site, state.len()))?;
                    let contents = state.get(site).ok_or_else(|| {
                        interface_concepts::reference_failure(
                            "task Cell state",
                            "Every actual Cell handle needs its existing admitted state.",
                            at,
                        )
                    })?;
                    let before = budget.used;
                    let next = build_value(Input::Join(Some(&value), &contents.contents), budget)?;
                    let next_backing = budget.used - before;
                    drop(std::mem::replace(&mut value, next));
                    budget.release(backing);
                    backing = next_backing;
                }
                Ok(Owner::Value(value))
            })?;
            this.publish(candidate, tx)
        })
    }
}

#[cfg(test)]
mod tests;
