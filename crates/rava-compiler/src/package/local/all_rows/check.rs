//! Each declared row joins one retained store in dependency order.
use super::{
    link::LinkedRow,
    originals::{RowPlan, RowPlans},
    routes::RowRoutes,
    schedule::RowSchedule,
    standard::StandardPlan,
};
use crate::{
    elaboration::{
        checked_rows::{
            CheckedRowSummary, RowAuthorities, check_row_with_imports,
            headers::PreparedImports,
            standard as checked_standard,
            store::{CheckedRowStore, StoredDependencyId, StoredRowId, StoredStandardId},
        },
        interface_concepts,
    },
    package::{
        external::{Digest, MAX_EDGES, MAX_INSTANCES},
        interface::admission::{Budget, MAXIMUM},
    },
};
use rava_source::{Diagnostic, Span};
use std::mem::size_of;

struct Completed<'a> {
    instance: &'a Digest,
    handle: StoredDependencyId,
}
pub(crate) struct CheckedPackageRows<'originals> {
    store: CheckedRowStore<'originals>,
    completed: Vec<Completed<'originals>>,
    standard: Option<StoredStandardId>,
    checked_rows: usize,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
impl<'originals> CheckedPackageRows<'originals> {
    pub(crate) fn store(&self) -> &CheckedRowStore<'originals> {
        &self.store
    }
    pub(crate) fn completed(&self) -> impl Iterator<Item = (&Digest, &StoredDependencyId)> {
        self.completed
            .iter()
            .map(|value| (value.instance, &value.handle))
    }
    #[cfg(test)]
    pub(crate) fn dependency(&self, instance: &Digest) -> Option<&StoredDependencyId> {
        self.completed
            .binary_search_by(|value| value.instance.cmp(instance))
            .ok()
            .map(|index| &self.completed[index].handle)
    }
    #[cfg(test)]
    pub(crate) fn standard(&self) -> Option<&StoredStandardId> {
        self.standard.as_ref()
    }
    pub(crate) fn checked_row_count(&self) -> usize {
        self.checked_rows
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    #[cfg(test)]
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}
type Binding<'a> = (&'a Digest, &'a StoredDependencyId);
struct Bindings<'a> {
    direct: Vec<Binding<'a>>,
    reachable: Vec<Binding<'a>>,
}
type Workspace<'a> = (
    Budget,
    Bindings<'a>,
    Vec<u8>,
    Vec<usize>,
    Vec<StoredRowId>,
    StoredRowId,
    StoredDependencyId,
    Option<StoredStandardId>,
    &'a RowPlan<'a, 'a>,
    &'a StandardPlan<'a, 'a>,
    std::slice::Iter<'a, RowPlan<'a, 'a>>,
    RowAuthorities<'a>,
    [usize; 24],
    Result<CheckedRowSummary<'a>, Vec<Diagnostic>>,
    Result<(), Vec<Diagnostic>>,
);
fn workspace_bytes() -> usize {
    size_of::<Workspace<'_>>()
}
fn invalid(at: Span, detail: &str) -> Diagnostic {
    interface_concepts::reference_failure("complete package rows", detail, at)
}
fn one(error: Diagnostic) -> Vec<Diagnostic> {
    vec![error]
}
fn external(budget: &Budget, automatic: usize, at: Span) -> Result<usize, Diagnostic> {
    budget.used().checked_sub(automatic).ok_or_else(|| {
        invalid(
            at,
            "The complete retained baseline must include each producer's existing owners.",
        )
    })
}
/// Admit a separately checked producer's complete overlap before retaining its output.
fn admit(budget: &mut Budget, retained: usize, peak: usize) -> Result<(), Diagnostic> {
    if peak < retained {
        return Err(invalid(
            budget.span(),
            "A producer's peak must include its complete retained output.",
        ));
    }
    budget.reserve(peak)?;
    budget.release(peak - retained);
    Ok(())
}
/// Replace transferred store/input owners with the store's newly admitted receipt.
fn transferred(
    budget: &mut Budget,
    old: usize,
    store: &CheckedRowStore<'_>,
) -> Result<(), Diagnostic> {
    budget.release(old);
    admit(budget, store.metadata_bytes(), store.peak_metadata_bytes())
}

/// `retained_metadata` includes the graph, schedule, parsed Local/Standard
/// originals, plans and every other live caller owner. These inputs outlive the result.
pub(crate) fn check_all_rows<'originals, 'captured: 'originals>(
    schedule: &RowSchedule<'captured>,
    plans: &'originals RowPlans<'originals, 'captured>,
    standard: &'originals StandardPlan<'originals, 'captured>,
    retained_metadata: usize,
) -> Result<CheckedPackageRows<'originals>, Vec<Diagnostic>> {
    let (mut rows, mut budget) =
        initialize(schedule, plans, standard, retained_metadata).map_err(one)?;
    populate(schedule, plans, standard, &mut rows, &mut budget)?;
    budget.release(workspace_bytes());
    rows.metadata_bytes = budget.used() - retained_metadata;
    rows.peak_metadata_bytes = budget.peak() - retained_metadata;
    Ok(rows)
}

fn initialize<'originals, 'captured: 'originals>(
    schedule: &RowSchedule<'captured>,
    plans: &'originals RowPlans<'originals, 'captured>,
    standard: &'originals StandardPlan<'originals, 'captured>,
    retained_metadata: usize,
) -> Result<(CheckedPackageRows<'originals>, Budget), Diagnostic> {
    let modules = schedule.modules();
    let at = modules.discovery().nodes()[0]
        .manifest_source()
        .span(0..0)
        .expect("manifest start");
    if !std::ptr::eq(modules, standard.modules()) {
        return Err(invalid(
            at,
            "The row schedule and captured Standard plan must share their exact module graph.",
        ));
    }
    let count = schedule.instances().count();
    if count == 0 || count > MAX_INSTANCES {
        return Err(invalid(
            at,
            "The complete driver needs its admitted bounded instance schedule.",
        ));
    }
    let expected = schedule.instances().try_fold(0usize, |sum, instance| {
        Ok::<_, Diagnostic>(sum.saturating_add(schedule.row_names(instance)?.count()))
    })?;
    if expected != plans.plans().len() {
        return Err(invalid(
            at,
            "The parsed plans must contain every scheduled source row exactly once.",
        ));
    }
    let minimum = modules
        .metadata_bytes()
        .saturating_add(schedule.metadata_bytes())
        .saturating_add(plans.metadata_bytes())
        .saturating_add(standard.parsed_metadata_bytes())
        .saturating_add(standard.metadata_bytes());
    if retained_metadata < minimum {
        return Err(invalid(
            at,
            "The caller retains the graph, source plans and parsed Standard owners for the whole driver.",
        ));
    }
    let mut budget = Budget::package(MAXIMUM, at, "complete package row metadata bytes");
    budget.reserve(retained_metadata)?;
    budget.reserve(size_of::<CheckedPackageRows<'_>>() + workspace_bytes())?;
    let store = CheckedRowStore::new(budget.used(), at)?;
    admit(
        &mut budget,
        store.metadata_bytes(),
        store.peak_metadata_bytes(),
    )?;
    let completed = budget.vector(count)?;
    let rows = CheckedPackageRows {
        store,
        completed,
        standard: None,
        checked_rows: 0,
        metadata_bytes: 0,
        peak_metadata_bytes: 0,
    };
    // The temporary store header has moved into the already admitted result.
    budget.release(size_of::<CheckedRowStore<'_>>());
    Ok((rows, budget))
}

fn populate<'originals, 'captured: 'originals>(
    schedule: &RowSchedule<'captured>,
    plans: &'originals RowPlans<'originals, 'captured>,
    standard: &'originals StandardPlan<'originals, 'captured>,
    rows: &mut CheckedPackageRows<'originals>,
    budget: &mut Budget,
) -> Result<(), Vec<Diagnostic>> {
    let at = budget.span();
    let modules = schedule.modules();
    let automatic =
        modules.metadata_bytes() + standard.parsed_metadata_bytes() + standard.metadata_bytes();
    let old_store = rows.store.metadata_bytes();
    let extra = external(budget, automatic + old_store, at).map_err(one)?;
    rows.standard = checked_standard::check_and_store(&mut rows.store, standard, extra)?;
    // Native declarations reserve bridge bindings in their owner modules.
    let bridges = crate::package::bridges::table_from(
        crate::package::native::declaration_sources(modules.discovery.nodes(), |node| {
            modules
                ._normalized
                .nodes()
                .iter()
                .find(|row| row.node() == node.id())
                .map(|row| row.instance_digest().clone())
        })
        .map_err(one)?,
    )
    .map_err(one)?;
    // An empty Standard plan leaves the store unchanged and creates no output.
    if rows.standard.is_some() {
        transferred(budget, old_store, &rows.store).map_err(one)?;
    }
    let mut plans = plans.plans().iter();
    for instance in schedule.instances() {
        let bindings = bindings(schedule, instance, &rows.completed, budget).map_err(one)?;
        let count = schedule.row_names(instance).map_err(one)?.count();
        let mut handles = budget.vector(count).map_err(one)?;
        for name in schedule.row_names(instance).map_err(one)? {
            let plan = plans.next().ok_or_else(|| {
                one(invalid(
                    at,
                    "Each scheduled row needs its exact next parsed plan.",
                ))
            })?;
            if plan.originals().row().instance() != instance
                || plan.originals().row().name() != name
            {
                return Err(one(invalid(
                    at,
                    "Parsed source plans retain the schedule's canonical instance and row order.",
                )));
            }
            let old_store = rows.store.metadata_bytes();
            let auto = modules.metadata_bytes() + schedule.metadata_bytes() + old_store;
            let routes = RowRoutes::new(
                schedule,
                plan,
                &rows.store,
                &bindings.direct,
                external(budget, auto, at).map_err(one)?,
            )
            .map_err(one)?;
            admit(
                budget,
                routes.metadata_bytes(),
                routes.peak_metadata_bytes(),
            )
            .map_err(one)?;
            let auto = modules.metadata_bytes() + routes.metadata_bytes() + old_store;
            let mut imports = PreparedImports::new(
                &routes,
                &rows.store,
                &bindings.reachable,
                rows.standard.as_ref(),
                external(budget, auto, at).map_err(one)?,
            )
            .map_err(one)?;
            admit(
                budget,
                imports.metadata_bytes(),
                imports.peak_metadata_bytes(),
            )
            .map_err(one)?;
            let auto =
                modules.metadata_bytes() + routes.metadata_bytes() + imports.metadata_bytes();
            let linked = LinkedRow::with_bridges(
                &routes,
                &mut imports,
                external(budget, auto, at).map_err(one)?,
                bridges.as_ref(),
            )
            .map_err(one)?;
            admit(
                budget,
                linked.metadata_bytes(),
                linked.peak_metadata_bytes(),
            )
            .map_err(one)?;
            let consumed = imports.metadata_bytes() + linked.metadata_bytes();
            let producer_baseline = external(budget, consumed, at).map_err(one)?;
            let (module, calls) = linked.into_parts();
            let summary = check_row_with_imports(
                module,
                calls,
                RowAuthorities {
                    originals: plan.sources(),
                    graph: None,
                    example_imports: None,
                },
                imports,
                producer_baseline,
            )?;
            budget.release(consumed);
            admit(
                budget,
                summary.metadata_bytes(),
                summary.peak_metadata_bytes(),
            )
            .map_err(one)?;
            let summary_bytes = summary.metadata_bytes();
            let extra = external(budget, old_store + summary_bytes, at).map_err(one)?;
            let handle = rows
                .store
                .append(summary, plan.originals(), extra)
                .map_err(one)?;
            transferred(budget, old_store + summary_bytes, &rows.store).map_err(one)?;
            handles.push(handle);
            rows.checked_rows += 1;
            let route_bytes = routes.metadata_bytes();
            drop(routes);
            budget.release(route_bytes);
        }
        let binding_bytes =
            (bindings.direct.capacity() + bindings.reachable.capacity()) * size_of::<Binding<'_>>();
        drop(bindings);
        budget.release(binding_bytes);
        let old_store = rows.store.metadata_bytes();
        let extra = external(budget, old_store, at).map_err(one)?;
        let handle = rows
            .store
            .complete_dependency(schedule, instance, &handles, extra)
            .map_err(one)?;
        transferred(budget, old_store, &rows.store).map_err(one)?;
        let position = rows
            .completed
            .binary_search_by(|value| value.instance.cmp(instance))
            .expect_err("each instance completes once");
        rows.completed
            .insert(position, Completed { instance, handle });
        let handle_bytes = handles.capacity() * size_of::<StoredRowId>();
        drop(handles);
        budget.release(handle_bytes);
    }
    if plans.next().is_some() {
        return Err(one(invalid(
            at,
            "Every parsed plan must be consumed by its exact scheduled row.",
        )));
    }
    Ok(())
}

/// Direct children and the deduplicated reachable closure borrow stable completed handles.
fn bindings<'a>(
    schedule: &RowSchedule<'_>,
    instance: &Digest,
    completed: &'a [Completed<'a>],
    budget: &mut Budget,
) -> Result<Bindings<'a>, Diagnostic> {
    let at = budget.span();
    let instances = schedule.modules().instances().instances();
    let root = instances
        .binary_search_by(|(key, _)| key.cmp(instance))
        .map_err(|_| invalid(at, "The scheduled instance needs its admitted graph entry."))?;
    let mut direct = budget.vector(instances[root].1.dependencies().len().min(instances.len()))?;
    let mut reachable = budget.vector(instances.len())?;
    let mut state = budget.vector::<u8>(instances.len())?;
    state.resize(instances.len(), 0);
    let mut pending = budget.vector(instances.len())?;
    for edge in instances[root].1.dependencies() {
        let child = instances
            .binary_search_by(|(key, _)| key.cmp(&edge.instance))
            .map_err(|_| invalid(at, "A direct dependency needs its exact captured instance."))?;
        if state[child] == 0 {
            pending.push(child);
        }
        state[child] = 2;
    }
    let mut edges = 0usize;
    while let Some(index) = pending.pop() {
        for edge in instances[index].1.dependencies() {
            edges += 1;
            if edges > MAX_EDGES {
                return Err(crate::package::diagnostics::limit(
                    "complete row dependency edges",
                    MAX_EDGES as u64,
                    edges as u64,
                    Some(at),
                ));
            }
            let child = instances
                .binary_search_by(|(key, _)| key.cmp(&edge.instance))
                .map_err(|_| {
                    invalid(
                        at,
                        "A reachable dependency needs its exact captured instance.",
                    )
                })?;
            if state[child] == 0 {
                state[child] = 1;
                pending.push(child);
            }
        }
    }
    for (index, (key, _)) in instances.iter().enumerate() {
        if state[index] == 0 {
            continue;
        }
        let found = completed
            .binary_search_by(|value| value.instance.cmp(key))
            .map_err(|_| {
                invalid(
                    at,
                    "Every reachable child is completed before its parent row.",
                )
            })?;
        let value = &completed[found];
        let binding = (value.instance, &value.handle);
        reachable.push(binding);
        if state[index] == 2 {
            direct.push(binding);
        }
    }
    let scratch = state.capacity() * size_of::<u8>() + pending.capacity() * size_of::<usize>();
    drop(pending);
    drop(state);
    budget.release(scratch);
    Ok(Bindings { direct, reachable })
}

#[cfg(test)]
mod tests;
