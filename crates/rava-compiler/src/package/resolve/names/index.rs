//! One immutable namespace map supplies borrowed exact-owner queries.
use super::*;
use crate::package::interface::admission::Budget;
use std::{cmp::Ordering, mem::size_of};

type Entry<'a> = (&'a ModuleIdentity, &'a Symbols);
type Workspace<'a> = (
    std::collections::btree_map::Iter<'a, ModuleIdentity, Symbols>,
    &'a [Entry<'a>],
    &'a ModuleIdentity,
    Option<&'a Symbols>,
    Option<Entry<'a>>,
    [usize; 4],
    Ordering,
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Result<Option<&'a Symbols>, Diagnostic>,
);
const WORKSPACE: usize =
    size_of::<Workspace<'static>>() + local::LinkedSymbols::query_work_metadata_bytes();

pub(in crate::package::resolve) struct NamespaceIndex<'a> {
    entries: Vec<Entry<'a>>,
    metadata_bytes: usize,
}
impl<'a> NamespaceIndex<'a> {
    pub(in crate::package::resolve) fn new(
        namespaces: &'a BTreeMap<ModuleIdentity, Symbols>,
        budget: &mut Budget,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Self, Diagnostic> {
        let before = budget.used();
        budget.reserve(size_of::<Self>() + WORKSPACE)?;
        charge(3)?;
        let mut entries: Vec<Entry<'a>> = budget.vector(namespaces.len())?;
        // The map iterator visits one admitted entry for each retained pair.
        charge(namespaces.len().saturating_mul(4).saturating_add(1))?;
        for entry in namespaces {
            if let Some(previous) = entries.last()
                && local::LinkedSymbols::compare_owner_with_work(previous.0, entry.0, charge)?
                    != Ordering::Less
            {
                return Err(crate::elaboration::interface_concepts::reference_failure(
                    "receiving source namespace",
                    "The complete namespace index keeps unique exact original owners.",
                    budget.span(),
                ));
            }
            entries.push(entry);
        }
        Ok(Self {
            entries,
            metadata_bytes: budget.used() - before,
        })
    }

    pub(in crate::package::resolve) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }

    pub(in crate::package::resolve) fn get(
        &self,
        owner: &ModuleIdentity,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<&'a Symbols>, Diagnostic> {
        charge(2)?;
        let (mut start, mut end) = (0, self.entries.len());
        while start < end {
            charge(5)?;
            let middle = start + (end - start) / 2;
            let (key, symbols) = self.entries[middle];
            match local::LinkedSymbols::compare_owner_with_work(key, owner, charge)? {
                Ordering::Less => start = middle + 1,
                Ordering::Greater => end = middle,
                Ordering::Equal => return Ok(Some(symbols)),
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests;
