//! One complete original-key inventory precedes row linking and checked imports.
use super::{CommonHeaderInventory, CommonHeaderRef, StandardHeaderInventory};
use crate::{
    elaboration::{
        checked_rows::{
            Budget, MAXIMUM,
            store::{CheckedRowStore, StoredDependencyId, StoredStandardId},
        },
        interface_concepts,
    },
    package::{
        interface::common::CommonSource,
        local::{all_rows::routes::RowRoutes, configured_modules::ConfiguredModuleSet},
    },
};
use rava_core::source_ownership::CheckedSourceModule;
use rava_source::{
    Diagnostic, Span,
    identity::{ModuleIdentity, SymbolKey},
    package_identity::{ContentSourceRow, Digest},
};
use std::{cmp::Ordering, mem::size_of};

mod captured;
mod install;
pub(in crate::elaboration::checked_rows) use install::CallableIdentityRef;
mod receiver;
mod semantic;
mod standard;
mod work;
use semantic::PreparedHeader;
#[cfg(test)]
pub(crate) use work::MAX_WORK as PREPARED_IMPORT_WORK;
use work::Work;

pub(crate) struct PreparedImports<'store, 'originals> {
    store: &'store CheckedRowStore<'originals>,
    modules: &'store ConfiguredModuleSet,
    row: &'store ContentSourceRow<'originals>,
    originals: &'store [CommonSource<'store>],
    inventories: Vec<CommonHeaderInventory<'store>>,
    standard: Option<StandardHeaderInventory<'store>>,
    sources: Vec<CheckedSourceModule<'store>>,
    keys: Vec<&'store SymbolKey>,
    semantic: Vec<PreparedHeader<'store>>,
    work: Work,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
pub(crate) struct PreparedModuleRef<'view, 'store> {
    source: CheckedSourceModule<'store>,
    declarations: &'view [CommonHeaderRef<'store>],
}
fn invalid(detail: &str, at: Span) -> Diagnostic {
    interface_concepts::reference_failure("prepared checked imports", detail, at)
}

impl<'store, 'originals> PreparedImports<'store, 'originals> {
    pub(in crate::elaboration::checked_rows) fn store(
        &self,
    ) -> &'store CheckedRowStore<'originals> {
        self.store
    }
    #[cfg(test)]
    pub(super) fn local(
        routes: &'store RowRoutes<'_, '_, 'originals>,
        store: &'store CheckedRowStore<'originals>,
        completed: &[(&Digest, &StoredDependencyId)],
        additional_retained: usize,
    ) -> Result<Self, Diagnostic> {
        Self::new(routes, store, completed, None, additional_retained)
    }
    pub(crate) fn new(
        routes: &'store RowRoutes<'_, '_, 'originals>,
        store: &'store CheckedRowStore<'originals>,
        completed: &[(&Digest, &StoredDependencyId)],
        standard: Option<&StoredStandardId>,
        additional_retained: usize,
    ) -> Result<Self, Diagnostic> {
        let modules = routes.modules();
        let row = routes.plan().originals().row();
        let at = routes.plan().sources()[0]
            .source
            .span(0..0)
            .expect("original row");
        let baseline = modules
            .metadata_bytes()
            .saturating_add(routes.metadata_bytes())
            .saturating_add(store.metadata_bytes())
            .saturating_add(additional_retained);
        let mut budget = Budget::package(MAXIMUM, at, "prepared import metadata bytes");
        budget.reserve(baseline)?;
        let query_workspace = super::inventory::query_work_metadata_bytes();
        budget.reserve(
            size_of::<Self>() + size_of::<Budget>() + size_of::<Work>() + query_workspace,
        )?;
        let mut work = Work::new(at);
        let standard_inventory =
            standard::inventory(modules, store, standard, &mut budget, &mut work)?;
        complete_bindings(
            modules,
            row.instance(),
            store,
            completed,
            &mut budget,
            &mut work,
        )?;
        let mut inventories = budget.vector(completed.len())?;
        let mut source_count = 0usize;
        let mut key_count = 0usize;
        for &(_, dependency) in completed {
            let common = store.common(dependency, at)?;
            source_count = source_count.saturating_add(common.modules().len());
            let headers = store.headers(dependency, at, budget.used() - store.metadata_bytes())?;
            budget.reserve(headers.peak_metadata_bytes())?;
            budget.release(headers.peak_metadata_bytes() - headers.metadata_bytes());
            for module in common.modules() {
                work.step(1)?;
                let source = headers.source_module(module.owner(), at)?;
                key_count = key_count.saturating_add(source.declarations().len());
            }
            inventories.push(headers);
            budget.release(size_of::<CommonHeaderInventory>());
        }
        if let (Some(standard), Some(headers)) = (standard, &standard_inventory) {
            let common = store.standard_common(standard, at)?;
            for module in common.modules() {
                work.step(1)?;
                let source = standard::source_module(headers, module.owner(), &mut work, at)?;
                source_count = source_count.saturating_add(1);
                key_count = key_count.saturating_add(source.declarations().len());
            }
        }
        captured::validate(
            modules,
            store,
            completed,
            &inventories,
            &mut budget,
            &mut work,
        )?;
        let mut sources = budget.vector(source_count)?;
        let mut keys = budget.vector(key_count)?;
        for ((_, dependency), headers) in completed.iter().zip(&inventories) {
            for module in store.common(dependency, at)?.modules() {
                let source = headers.source_module(module.owner(), at)?;
                sources.push(source);
            }
        }
        if let (Some(standard), Some(headers)) = (standard, &standard_inventory) {
            let common = store.standard_common(standard, at)?;
            for module in common.modules() {
                let source = standard::source_module(headers, module.owner(), &mut work, at)?;
                sources.push(source);
            }
        }
        work::sort(&mut sources, |a, b| {
            work.owners(a.owner(), b.owner())?;
            Ok(a.owner().cmp(b.owner()))
        })?;
        for pair in sources.windows(2) {
            work.owners(pair[0].owner(), pair[1].owner())?;
            if pair[0].owner() == pair[1].owner() {
                return Err(invalid(
                    "Each imported original module needs one completed owner.",
                    at,
                ));
            }
        }
        // Every admitted declaration belongs to this exact checked module.
        // Unique sorted source owners establish the outer key component once.
        let key_workspace = crate::package::local::LinkedSymbols::query_work_metadata_bytes()
            + 10 * size_of::<usize>()
            + size_of::<rava_core::source_ownership::CheckedSourceDeclaration<'_>>();
        budget.reserve(key_workspace)?;
        for source in &sources {
            work.step(3)?;
            let start = keys.len();
            for declaration in source.declarations() {
                work.step(3)?;
                keys.push(declaration.key());
            }
            crate::package::local::LinkedSymbols::sort_with_work(
                &mut keys[start..],
                &mut |count| work.step(count),
                |a, b, charge| {
                    crate::package::local::LinkedSymbols::compare_key_name_with_work(a, b, charge)
                },
            )?;
            for pair in keys[start..].windows(2) {
                work.step(2)?;
                if crate::package::local::LinkedSymbols::compare_key_name_with_work(
                    pair[0],
                    pair[1],
                    &mut |n| work.step(n),
                )? == Ordering::Equal
                {
                    return Err(invalid(
                        "Each imported original declaration needs one canonical key.",
                        at,
                    ));
                }
            }
        }
        work.step(1)?;
        if keys.len() != key_count {
            return Err(invalid(
                "The prepared key inventory needs every admitted declaration.",
                at,
            ));
        }
        budget.release(key_workspace);
        let semantic = semantic::prepare(
            store,
            completed,
            &inventories,
            standard.zip(standard_inventory.as_ref()),
            &mut budget,
            &mut work,
        )?;
        budget.release(size_of::<Budget>() + size_of::<Work>() + query_workspace);
        Ok(Self {
            store,
            modules,
            row,
            originals: routes.plan().sources(),
            inventories,
            standard: standard_inventory,
            sources,
            keys,
            semantic,
            work,
            metadata_bytes: budget.used() - baseline,
            peak_metadata_bytes: budget.peak() - baseline,
        })
    }
    pub(crate) fn source_modules(&self) -> &[CheckedSourceModule<'store>] {
        &self.sources
    }
    pub(crate) fn keys(&self) -> impl ExactSizeIterator<Item = &SymbolKey> {
        self.keys.iter().copied()
    }
    #[cfg(test)]
    pub(crate) fn headers(&self, owner: &ModuleIdentity) -> Option<PreparedModuleRef<'_, 'store>> {
        module_headers(
            &self.sources,
            &self.inventories,
            self.standard.as_ref(),
            owner,
        )
    }
    /// The caller admits these header index searches before borrowing both views.
    pub(crate) fn with_headers_and_work<T>(
        &mut self,
        owner: &ModuleIdentity,
        operation: impl FnOnce(
            Option<PreparedModuleRef<'_, 'store>>,
            &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
        ) -> T,
    ) -> T {
        let headers = module_headers(
            &self.sources,
            &self.inventories,
            self.standard.as_ref(),
            owner,
        );
        let work = &mut self.work;
        operation(headers, &mut |count| work.step(count))
    }
    pub(crate) fn matches_routes(&self, routes: &RowRoutes<'_, '_, '_>) -> bool {
        std::ptr::eq(self.modules, routes.modules())
            && std::ptr::eq(self.row, routes.plan().originals().row())
            && std::ptr::eq(self.originals, routes.plan().sources())
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
    pub(crate) fn admit_work(&mut self, count: usize) -> Result<(), Diagnostic> {
        self.work.step(count)
    }
    #[cfg(test)]
    pub(crate) fn work_remaining_for_test(&self) -> usize {
        self.work.remaining()
    }
    pub(in crate::elaboration) fn validate_receiver(
        &mut self,
        calls: &crate::standard_intrinsics::Calls,
        authorities: &super::super::RowAuthorities<'_>,
        budget: &mut Budget,
    ) -> Result<(), Diagnostic> {
        receiver::validate(
            self.originals,
            &self.sources,
            &self.keys,
            &self.inventories,
            self.standard.as_ref(),
            &self.semantic,
            calls,
            authorities,
            budget,
            &mut self.work,
        )
    }
    #[cfg(test)]
    pub(crate) fn validate_receiver_for_test(
        &mut self,
        calls: &crate::standard_intrinsics::Calls,
        authorities: &super::super::RowAuthorities<'_>,
        budget: &mut Budget,
    ) -> Result<(), Diagnostic> {
        self.validate_receiver(calls, authorities, budget)
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn semantic_headers(
        &self,
    ) -> impl Iterator<
        Item = (
            &super::AdmittedHeader<'store>,
            Option<&crate::elaboration::checked_rows::store::StoredFamilyId>,
        ),
    > {
        self.semantic.iter().filter_map(|entry| {
            entry
                .form
                .as_ref()
                .map(|form| (form, entry.family.as_ref()))
        })
    }
}
fn module_headers<'view, 'store>(
    sources: &[CheckedSourceModule<'store>],
    inventories: &'view [CommonHeaderInventory<'store>],
    standard: Option<&'view StandardHeaderInventory<'store>>,
    owner: &ModuleIdentity,
) -> Option<PreparedModuleRef<'view, 'store>> {
    let source = sources
        .binary_search_by(|s| s.owner().cmp(owner))
        .ok()
        .map(|i| sources[i])?;
    let declarations = match owner {
        ModuleIdentity::Local { instance, .. } => inventories
            .binary_search_by(|h| h.instance().as_str().cmp(instance))
            .ok()
            .map(|i| inventories[i].declarations())?,
        ModuleIdentity::Standard { .. } => standard?.declarations(),
        _ => return None,
    };
    let start = declarations.partition_point(|h| h.key().module.cmp(owner) == Ordering::Less);
    let end = declarations.partition_point(|h| h.key().module.cmp(owner) != Ordering::Greater);
    Some(PreparedModuleRef {
        source,
        declarations: &declarations[start..end],
    })
}
impl<'view, 'store> PreparedModuleRef<'view, 'store> {
    pub(crate) fn source(&self) -> CheckedSourceModule<'store> {
        self.source
    }
    pub(crate) fn declarations(
        &self,
    ) -> impl ExactSizeIterator<Item = &'view CommonHeaderRef<'store>> {
        self.declarations.iter()
    }
    #[cfg(test)]
    pub(crate) fn get(&self, key: &SymbolKey) -> Option<&'view CommonHeaderRef<'store>> {
        self.declarations
            .binary_search_by(|h| h.key().cmp(key))
            .ok()
            .map(|i| &self.declarations[i])
    }
}
fn complete_bindings(
    modules: &ConfiguredModuleSet,
    own: &Digest,
    store: &CheckedRowStore<'_>,
    completed: &[(&Digest, &StoredDependencyId)],
    budget: &mut Budget,
    work: &mut Work,
) -> Result<(), Diagnostic> {
    let at = budget.span();
    let instances = modules.instances().instances();
    if completed.len() > instances.len() {
        return Err(invalid(
            "Prepared imports need the exact reachable dependency inventory.",
            at,
        ));
    }
    for pair in completed.windows(2) {
        work.step(pair[0].0.as_str().len() + pair[1].0.as_str().len())?;
        if pair[0].0 >= pair[1].0 {
            return Err(invalid(
                "Completed import handles must be unique and in canonical order.",
                at,
            ));
        }
    }
    let before = budget.used();
    budget.reserve(2 * size_of::<Vec<usize>>())?;
    let mut seen = budget.vector(instances.len())?;
    seen.resize(instances.len(), false);
    let mut pending = budget.vector(instances.len())?;
    let root = work::find(instances, |(key, _)| {
        work.step(key.as_str().len() + own.as_str().len())?;
        Ok(key.cmp(own))
    })?
    .ok_or_else(|| invalid("The row needs its exact admitted instance graph.", at))?;
    seen[root] = true;
    pending.push(root);
    while let Some(index) = pending.pop() {
        work.step(1)?;
        for edge in instances[index].1.dependencies() {
            work.step(edge.instance.as_str().len())?;
            let child = work::find(instances, |(key, _)| {
                work.step(key.as_str().len() + edge.instance.as_str().len())?;
                Ok(key.cmp(&edge.instance))
            })?
            .ok_or_else(|| invalid("Every dependency edge needs its admitted instance.", at))?;
            if !seen[child] {
                seen[child] = true;
                pending.push(child);
            }
        }
    }
    seen[root] = false;
    work.step(seen.len())?;
    if seen.iter().filter(|&&present| present).count() != completed.len() {
        return Err(invalid(
            "Prepared imports need every transitive dependency exactly once.",
            at,
        ));
    }
    for &(digest, handle) in completed {
        work.step(digest.as_str().len())?;
        let index = work::find(instances, |(key, _)| {
            work.step(key.as_str().len() + digest.as_str().len())?;
            Ok(key.cmp(digest))
        })?
        .ok_or_else(|| invalid("A completed import must belong to this admitted graph.", at))?;
        if !seen[index] || store.instance(handle, at)? != digest {
            return Err(invalid(
                "A completed handle must identify this exact reachable instance.",
                at,
            ));
        }
    }
    drop(pending);
    drop(seen);
    budget.release(budget.used() - before);
    Ok(())
}

#[cfg(test)]
mod tests;
