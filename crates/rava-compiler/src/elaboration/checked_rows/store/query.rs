//! Completed family searches keep their exact store and full-key authority.
use super::*;
use crate::package::local::LinkedSymbols;
use std::cmp::Ordering;

pub(super) const fn workspace_bytes() -> usize {
    size_of::<&'static CheckedRowStore<'static>>()
        + size_of::<&'static [StoredFamily]>()
        + size_of::<&'static StoredFamily>()
        + 2 * size_of::<&'static SymbolKey>()
        + size_of::<&'static StoredDependency>()
        + size_of::<&'static super::super::standard::StoredStandard<'static>>()
        + size_of::<&mut dyn FnMut(usize) -> Result<(), Diagnostic>>()
        + size_of::<StoredFamilyId>()
        + size_of::<Result<Option<StoredFamilyId>, Diagnostic>>()
        + size_of::<Result<Option<usize>, Diagnostic>>()
        + size_of::<Ordering>()
        + size_of::<Span>()
        + size_of::<[usize; 8]>()
        + LinkedSymbols::query_work_metadata_bytes()
}

pub(in crate::elaboration::checked_rows) fn find(
    store: &CheckedRowStore<'_>,
    families: &[StoredFamily],
    key: &SymbolKey,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<usize>, Diagnostic> {
    charge(3)?;
    let (mut low, mut high) = (0, families.len());
    while low < high {
        // Bounds, family/member selection, owner branch, retained checker/body
        // and source-origin selection precede the borrowed full-key comparison.
        charge(16)?;
        let middle = low + (high - low) / 2;
        let original = store.family_key(&families[middle]);
        match LinkedSymbols::compare_key_with_work(original, key, &mut |n| charge(n))? {
            Ordering::Less => low = middle + 1,
            Ordering::Greater => high = middle,
            Ordering::Equal => return Ok(Some(middle)),
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
