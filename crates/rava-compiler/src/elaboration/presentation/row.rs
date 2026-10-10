//! Owned display routes projected from the row's checked original import edges.
use super::*;
use crate::package::local::{
    CheckedImport,
    all_rows::routes::{RowRoutes, RowTarget},
};

#[derive(Debug)]
pub(super) struct OwnedRoute {
    source: PhysicalSourceId,
    target: PhysicalSourceId,
    alias: String,
}
#[derive(Clone, Copy)]
pub(super) struct Route<'a> {
    source: PhysicalSourceId,
    target: &'a ModuleIdentity,
    alias: &'a str,
}
impl<'a> Route<'a> {
    pub(super) fn checked(import: &'a CheckedImport) -> Self {
        Self {
            source: import.physical_source(),
            target: import.target(),
            alias: import.alias(),
        }
    }
    pub(super) fn physical_source(&self) -> PhysicalSourceId {
        self.source
    }
    pub(super) fn target(&self) -> &'a ModuleIdentity {
        self.target
    }
    pub(super) fn alias(&self) -> &'a str {
        self.alias
    }
}
impl OwnedRoute {
    pub(super) fn borrowed<'a>(&'a self, owners: &'a SourceOwnershipTable) -> Route<'a> {
        Route {
            source: self.source,
            target: owners
                .owner(self.target.file, self.target.revision)
                .expect("checked row route owner"),
            alias: &self.alias,
        }
    }
}
impl NamePresentation {
    pub(crate) fn checked_row(
        routes: &RowRoutes<'_, '_, '_>,
        symbols: Arc<LinkedSymbols>,
        owners: Arc<SourceOwnershipTable>,
        retained: usize,
        public: &BTreeSet<String>,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Self, Diagnostic> {
        let originals = routes.plan().sources();
        let at = originals[0]
            .source
            .span(0..0)
            .expect("checked original start");
        // Existing tables are already present in the caller's retained ledger.
        let baseline = retained
            .checked_sub(
                symbols.metadata_bytes() + owners.metadata_bytes() + 2 * size_of::<usize>(),
            )
            .ok_or_else(|| invalid(at))?;
        // The shared constructor visits symbol aliases twice and sorts the owned
        // alias/public indexes. Admit that concrete projection before it starts.
        let depth = symbols.entry_count().checked_ilog2().unwrap_or(0) as usize + 2;
        for (spelling, key) in symbols.entries() {
            charge(2 + spelling.len())?;
            if matches!(key.kind, SymbolKind::Case | SymbolKind::Constant) {
                let owner = key.module.domain().map_or(64, |name| name.len() + 64);
                charge(
                    (spelling.len() + owner + key.name.iter().map(String::len).sum::<usize>() + 4)
                        .saturating_mul(2 * depth),
                )?;
            }
        }
        for name in public {
            charge((name.len() + 1).saturating_mul(depth))?;
        }
        let mut names = Self::with_inputs(None, baseline, symbols, owners, 0, public, at, None)?;
        let mut count = 0usize;
        let mut alias_bytes = 0usize;
        for source in 0..originals.len() {
            for import in routes.imports(source).ok_or_else(|| invalid(at))? {
                charge(1)?;
                count += 1;
                alias_bytes = alias_bytes.saturating_add(import.original().alias.len());
            }
        }
        names.reserve(
            count
                .saturating_mul(size_of::<OwnedRoute>() + size_of::<usize>())
                .saturating_add(alias_bytes),
            at,
        )?;
        names
            .row_routes
            .try_reserve_exact(count)
            .map_err(|_| invalid(at))?;
        names
            .routes
            .try_reserve_exact(count)
            .map_err(|_| invalid(at))?;
        names.reserve(
            (names.row_routes.capacity() - count) * size_of::<OwnedRoute>()
                + (names.routes.capacity() - count) * size_of::<usize>(),
            at,
        )?;
        let owner_lookup = 2 * crate::package::interface::admission::btree_comparisons(
            names.owners.source_count(),
        ) + 1;
        for (source, original) in originals.iter().enumerate() {
            charge(owner_lookup + original.owner.domain().map_or(64, |name| name.len() + 64) + 3)?;
            if names
                .owners
                .owner(original.source.file(), original.source.revision())
                != Some(original.owner)
            {
                return Err(invalid(at));
            }
            for import in routes.imports(source).ok_or_else(|| invalid(at))? {
                let target = match import.target() {
                    RowTarget::Own { source } => originals[*source].owner,
                    RowTarget::Standard { source } => routes.modules().sources()[*source].module(),
                    RowTarget::Dependency { module, .. } => module,
                };
                let target = names
                    .owners
                    .module_with_work(target, charge)?
                    .ok_or_else(|| invalid(at))?;
                let written = &import.original().alias;
                charge(written.len() + 1)?;
                let mut alias = String::new();
                alias
                    .try_reserve_exact(written.len())
                    .map_err(|_| invalid(at))?;
                names.reserve(alias.capacity() - written.len(), at)?;
                alias.push_str(written);
                names.row_routes.push(OwnedRoute {
                    source: PhysicalSourceId::of(original.source),
                    target: PhysicalSourceId::of(target.snapshot()),
                    alias,
                });
            }
        }
        names.routes.extend(0..count);
        // Each comparison uses fixed snapshot keys, canonical target identities
        // and an authored alias. The sort has a bounded index-only workspace.
        let depth = count.checked_ilog2().unwrap_or(0) as usize + 2;
        charge(count.saturating_mul(owner_lookup + 3))?;
        let width = names
            .row_routes
            .iter()
            .map(|r| {
                let target = r.borrowed(&names.owners).target;
                r.alias.len() + target.domain().map_or(64, |name| name.len() + 64) + 8
            })
            .max()
            .unwrap_or(0);
        charge(
            count
                .saturating_mul(depth)
                .saturating_mul(width.saturating_add(2 * owner_lookup))
                .saturating_mul(2),
        )?;
        let rows = &names.row_routes;
        let owners = &names.owners;
        names.routes.sort_unstable_by(|&a, &b| {
            let a = rows[a].borrowed(owners);
            let b = rows[b].borrowed(owners);
            a.source
                .cmp(&b.source)
                .then(a.target.cmp(b.target))
                .then(a.alias.cmp(b.alias))
        });
        Ok(names)
    }
}
