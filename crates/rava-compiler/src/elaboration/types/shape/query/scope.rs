//! A complete negative namespace statement for one immutable checked-row loan.
use super::*;

pub(in crate::elaboration) struct CatalogScope<'a, 'm> {
    view: checked_rows::CheckedRowView<'a, 'm>,
    catalog: catalog::Identity,
}
impl<'a, 'm> CatalogScope<'a, 'm> {
    pub(in crate::elaboration) fn prepare(
        view: checked_rows::CheckedRowView<'a, 'm>,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<Self>, Diagnostic> {
        charge(4)?;
        let checker = view.checker();
        // A failed original-owner admission can never establish an exemption.
        if matches!(&checker.standard_intrinsics.source_ownership, Some(Err(_))) {
            return Ok(None);
        }
        let catalog = catalog::Identity::new(charge)?;
        if !disjoint_tree(&checker.concepts, catalog, charge)? {
            return Ok(None);
        }
        charge(3)?;
        let imported = &checker.imported_headers.nominals;
        let count = imported.len();
        let mut index = 0;
        while index < count {
            charge(3)?;
            if !catalog.excludes(&imported[index].name, charge)? {
                return Ok(None);
            }
            index += 1;
        }
        charge(1)?;
        if !disjoint_tree(&checker.declarations, catalog, charge)?
            || !disjoint_tree(&checker.standard_intrinsics.declarations, catalog, charge)?
        {
            return Ok(None);
        }
        charge(2)?;
        Ok(Some(Self { view, catalog }))
    }

    pub(super) fn current(
        &self,
        view: checked_rows::CheckedRowView<'_, '_>,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<bool, Diagnostic> {
        // Exact immutable row identity and current sealed catalog identity.
        charge(4)?;
        Ok(std::ptr::from_ref(self.view.checker()).cast::<()>()
            == std::ptr::from_ref(view.checker()).cast::<()>()
            && self.catalog.current(charge)?)
    }
    // None: ineligible; Some(None): this invocation proved catalog absence;
    // Some(Some): the exact original winner under the certified namespace.
    pub(super) fn select(
        &self,
        view: checked_rows::CheckedRowView<'_, '_>,
        name: &str,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<Option<catalog::Selection>>, Diagnostic> {
        charge(4)?;
        if std::ptr::from_ref(self.view.checker()).cast::<()>()
            != std::ptr::from_ref(view.checker()).cast::<()>()
            || !self.catalog.current(charge)?
        {
            return Ok(None);
        }
        // Special carriers retain the complete ordinary precedence path.
        if super::carrier_binding(name, charge)?.is_some()
            || starts_with(name, "$Validated:", charge)?
        {
            return Ok(None);
        }
        let selected = self.catalog.lookup(name, charge)?;
        charge(2)?;
        Ok(Some(selected))
    }
}

fn tree_levels(
    count: usize,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<usize, Diagnostic> {
    charge(3)?;
    let (mut levels, mut minimum) = (1usize, 11usize);
    loop {
        charge(2)?;
        if count < minimum {
            return Ok(levels);
        }
        charge(6)?;
        levels += 1;
        let Some(next) = minimum
            .checked_mul(6)
            .and_then(|value| value.checked_add(5))
        else {
            return Ok(levels);
        };
        minimum = next;
    }
}

fn disjoint_tree<V>(
    entries: &BTreeMap<String, V>,
    catalog: catalog::Identity,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<bool, Diagnostic> {
    charge(2)?;
    let count = entries.len();
    if count == 0 {
        return Ok(true);
    }
    let levels = tree_levels(count, charge)?;
    // Pinned B=6 iterator setup and every possible ascent/descent are admitted.
    charge(3 + 2 * levels)?;
    let mut names = entries.keys();
    loop {
        charge(4 + 2 * levels)?;
        let Some(name) = names.next() else {
            return Ok(true);
        };
        if !catalog.excludes(name, charge)? {
            return Ok(false);
        }
    }
}

type PreparationWorkspace<'a, 'm> = (
    checked_rows::CheckedRowView<'a, 'm>,
    &'a Checker<'m>,
    &'a Calls,
    &'a BTreeMap<String, CheckedConcept>,
    &'a BTreeMap<String, Declaration>,
    &'a BTreeMap<String, DeclarationOrigin>,
    std::collections::btree_map::Keys<'a, String, CheckedConcept>,
    std::collections::btree_map::Keys<'a, String, Declaration>,
    std::collections::btree_map::Keys<'a, String, DeclarationOrigin>,
    // These loans carry only pointer-sized headers; no imported row is copied.
    &'a Vec<()>,
    &'a (),
    [usize; 2],
    [&'a str; 2],
    Option<&'a String>,
    catalog::Identity,
    CatalogScope<'a, 'm>,
    Option<CatalogScope<'a, 'm>>,
    [usize; 8],
    Option<usize>,
    bool,
    [&'a mut dyn FnMut(usize) -> Result<(), Diagnostic>; 3],
    [Result<(), Diagnostic>; 4],
    [Result<bool, Diagnostic>; 2],
    Result<usize, Diagnostic>,
    [Result<Option<CatalogScope<'a, 'm>>, Diagnostic>; 2],
);
pub(in crate::elaboration) fn preparation_workspace_bytes() -> usize {
    size_of::<PreparationWorkspace<'_, '_>>() + catalog::workspace_bytes()
}

pub(super) fn selection_workspace_bytes() -> usize {
    size_of::<(
        &CatalogScope<'_, '_>,
        Option<&CatalogScope<'_, '_>>,
        [*const (); 2],
        &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
        checked_rows::CheckedRowView<'_, '_>,
        [&Checker<'_>; 2],
        &str,
        bool,
        Option<catalog::Selection>,
        Option<Option<catalog::Selection>>,
        [Result<Option<Option<catalog::Selection>>, Diagnostic>; 2],
        Result<bool, Diagnostic>,
        &mut SemanticShape<'_>,
        [Result<(), Diagnostic>; 2],
    )>()
}

#[cfg(test)]
mod tests;
