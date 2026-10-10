//! Each original source row keeps its own checked module-routing authority.
use super::{
    originals::RowPlan,
    schedule::{RowSchedule, input, vector},
};
use crate::{
    elaboration::checked_rows::store::{CheckedRowStore, StoredDependencyId},
    package::{
        external::{Digest, MAX_DIRECT_EDGES, MAX_MODULES},
        local::{configured_modules::ConfiguredModuleSet, inputs::LocalMetadataBudget},
    },
};
use rava_source::{Diagnostic, Span, identity::ModuleIdentity};
use std::{mem::size_of, ops::Range};

mod bind;
mod order;

/// The caller retains parsed originals/plans, handle inputs and other live owners
/// in `additional_retained`. Modules, schedule and store are counted here once.
pub(crate) struct RowRoutes<'plan, 'parsed, 'captured> {
    modules: &'captured ConfiguredModuleSet,
    plan: &'plan RowPlan<'parsed, 'captured>,
    imports: Vec<RowImport<'parsed>>,
    _by_alias: Vec<usize>,
    ranges: Vec<Range<usize>>,
    order: Vec<usize>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
pub(crate) struct RowImport<'parsed> {
    source: usize,
    ordinal: usize,
    original: &'parsed rava_syntax::Import,
    target: RowTarget,
    _binding: Option<Span>,
}
pub(crate) enum RowTarget {
    Own {
        source: usize,
    },
    /// An index into the exact captured module set's physical source inventory.
    Standard {
        source: usize,
    },
    Dependency {
        _dependency: StoredDependencyId,
        module: ModuleIdentity,
    },
}
impl<'plan, 'parsed, 'captured> RowRoutes<'plan, 'parsed, 'captured> {
    pub(crate) fn new(
        schedule: &RowSchedule<'captured>,
        plan: &'plan RowPlan<'parsed, 'captured>,
        store: &CheckedRowStore<'_>,
        completed: &[(&Digest, &StoredDependencyId)],
        additional_retained: usize,
    ) -> Result<Self, Diagnostic> {
        let modules = schedule.modules();
        let fallback = modules.discovery().nodes()[0].manifest_source();
        let at = fallback.span(0..0).ok();
        let baseline = modules
            .metadata_bytes()
            .saturating_add(schedule.metadata_bytes())
            .saturating_add(store.metadata_bytes())
            .saturating_add(additional_retained);
        let mut budget = LocalMetadataBudget::from_retained(baseline, at)?;
        budget.reserve(size_of::<Self>(), at)?;
        if plan.sources().is_empty() || plan.sources().len() > MAX_MODULES {
            return Err(input(
                fallback,
                "A source route needs the admitted bounded local module row.",
            ));
        }
        bind::originals(schedule, plan)?;
        let caller = plan.originals().row().instance();
        let manifest = schedule.manifest_source(caller)?;
        let manifest_at = manifest.span(0..0).expect("manifest snapshot");
        if completed.len() > MAX_DIRECT_EDGES
            || completed.windows(2).any(|pair| pair[0].0 >= pair[1].0)
        {
            return Err(input(
                manifest,
                "Completed dependency bindings must be unique and in canonical instance order.",
            ));
        }
        let instance = modules
            .instances()
            .instance(caller.as_str())
            .ok_or_else(|| {
                input(
                    manifest,
                    "The routed row needs its admitted package instance.",
                )
            })?;
        for &(key, handle) in completed {
            if !instance
                .dependencies()
                .iter()
                .any(|edge| &edge.instance == key)
                || store.instance(handle, manifest_at)? != key
            {
                return Err(input(
                    manifest,
                    "Each completed handle must identify an exact direct dependency of this row.",
                ));
            }
        }
        let count = plan.sources().iter().fold(0usize, |total, source| {
            total.saturating_add(source.declarations.imports.len())
        });
        let mut imports = vector(count, &mut budget, manifest)?;
        let mut by_alias = vector::<usize>(count, &mut budget, manifest)?;
        let mut ranges = vector::<Range<usize>>(plan.sources().len(), &mut budget, manifest)?;
        let mut order = vector::<usize>(plan.sources().len(), &mut budget, manifest)?;
        let mut offset = 0;
        for source in plan.sources() {
            let end = offset + source.declarations.imports.len();
            ranges.push(offset..end);
            offset = end;
        }
        by_alias.extend(0..count);
        let original = |index: usize| {
            let source = ranges.partition_point(|range| range.end <= index);
            (
                source,
                &plan.sources()[source].declarations.imports[index - ranges[source].start],
            )
        };
        by_alias.sort_unstable_by(|&a, &b| {
            let (source_a, a_import) = original(a);
            let (source_b, b_import) = original(b);
            source_a
                .cmp(&source_b)
                .then_with(|| a_import.alias.cmp(&b_import.alias))
                .then(a.cmp(&b))
        });
        bind::aliases(plan, &ranges, &by_alias)?;
        let before_scratch = budget.used();
        budget.reserve(size_of::<Vec<usize>>(), Some(manifest_at))?;
        let standard_count = modules
            .sources()
            .iter()
            .filter(|source| matches!(source.module(), ModuleIdentity::Standard { .. }))
            .count();
        let mut standard = vector(standard_count, &mut budget, manifest)?;
        standard.extend(
            modules
                .sources()
                .iter()
                .enumerate()
                .filter_map(|(index, source)| {
                    matches!(source.module(), ModuleIdentity::Standard { .. }).then_some(index)
                }),
        );
        standard.sort_unstable_by(|&a, &b| {
            bind::domain(modules.sources()[a].module())
                .cmp(bind::domain(modules.sources()[b].module()))
        });
        for source in 0..plan.sources().len() {
            for (ordinal, original) in plan.sources()[source]
                .declarations
                .imports
                .iter()
                .enumerate()
            {
                let (target, binding) = bind::target(
                    modules,
                    plan,
                    source,
                    original,
                    &standard,
                    store,
                    completed,
                    &mut budget,
                )?;
                imports.push(RowImport {
                    source,
                    ordinal,
                    original,
                    target,
                    _binding: binding,
                });
            }
        }
        let mut peak = budget.used();
        // Dependency owner strings survive; only the Standard lookup index drops.
        let scratch = size_of::<Vec<usize>>() + standard.capacity() * size_of::<usize>();
        debug_assert!(budget.used() >= before_scratch + scratch);
        drop(standard);
        budget.release(scratch);
        peak = peak.max(order::build(
            plan,
            &imports,
            &ranges,
            &mut order,
            &mut budget,
        )?);
        Ok(Self {
            modules,
            plan,
            imports,
            _by_alias: by_alias,
            ranges,
            order,
            metadata_bytes: budget.used() - baseline,
            peak_metadata_bytes: peak - baseline,
        })
    }
    pub(crate) fn plan(&self) -> &'plan RowPlan<'parsed, 'captured> {
        self.plan
    }
    pub(crate) fn modules(&self) -> &'captured ConfiguredModuleSet {
        self.modules
    }
    pub(crate) fn imports(&self, source: usize) -> Option<&[RowImport<'parsed>]> {
        self.ranges
            .get(source)
            .map(|range| &self.imports[range.clone()])
    }
    #[cfg(test)]
    pub(crate) fn alias(&self, source: usize, alias: &str) -> Option<&RowImport<'parsed>> {
        self._by_alias
            .binary_search_by(|&index| {
                self.imports[index]
                    .source
                    .cmp(&source)
                    .then_with(|| self.imports[index].original.alias.as_str().cmp(alias))
            })
            .ok()
            .map(|index| &self.imports[self._by_alias[index]])
    }
    pub(crate) fn order(&self) -> &[usize] {
        &self.order
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}
impl RowImport<'_> {
    pub(crate) fn source(&self) -> usize {
        self.source
    }
    pub(crate) fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub(crate) fn original(&self) -> &rava_syntax::Import {
        self.original
    }
    pub(crate) fn target(&self) -> &RowTarget {
        &self.target
    }
    #[cfg(test)]
    pub(crate) fn binding(&self) -> Option<Span> {
        self._binding
    }
    #[cfg(test)]
    pub(crate) fn branch(&self) -> crate::package::local::imports::ImportBranch {
        use crate::package::local::imports::ImportBranch;
        match self.target {
            RowTarget::Own { .. } => ImportBranch::Own,
            RowTarget::Standard { .. } => ImportBranch::Standard,
            RowTarget::Dependency { .. } => ImportBranch::Dependency,
        }
    }
}
#[cfg(test)]
mod tests;
