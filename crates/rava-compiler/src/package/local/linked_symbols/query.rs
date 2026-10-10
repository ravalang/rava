//! Fallible queries keep ordinary index authority and admit inspected prefixes.
use super::*;
use std::cmp::Ordering;

// Concrete simultaneous binary-search and nested key/text callback frames.
type QueryFrame<'a> = (
    &'a LinkedSymbols,
    &'a [LinkedSymbol],
    &'a [usize],
    &'a [std::ops::Range<usize>],
    std::ops::Range<usize>,
    Option<usize>,
    &'a SymbolKey,
    &'a str,
    [&'a (); 4],
    SymbolKind,
    Option<&'a String>,
    [usize; 4],
    Ordering,
);
type ComparisonFrame<'a> = (
    [&'a SymbolKey; 2],
    [&'a ModuleIdentity; 2],
    [&'a str; 2],
    [&'a [u8]; 2],
    std::iter::Zip<std::slice::Iter<'a, String>, std::slice::Iter<'a, String>>,
    std::ops::Range<usize>,
    [Ordering; 3],
);
pub(super) const WORKSPACE: usize = size_of::<QueryFrame<'static>>()
    + size_of::<ComparisonFrame<'static>>()
    + size_of::<&mut dyn FnMut(usize) -> Result<(), Diagnostic>>()
    + size_of::<(
        std::iter::Enumerate<std::slice::Iter<'static, u8>>,
        std::slice::Iter<'static, u8>,
        Option<usize>,
        [usize; 3],
    )>()
    + size_of::<Diagnostic>()
    + size_of::<Result<Ordering, Diagnostic>>()
    + size_of::<Result<Option<usize>, Diagnostic>>()
    + size_of::<Result<Option<&'static str>, Diagnostic>>()
    + size_of::<Result<Option<&'static SymbolKey>, Diagnostic>>();

fn find<T, C: FnMut(usize) -> Result<(), Diagnostic>>(
    values: &[T],
    charge: &mut C,
    mut compare: impl FnMut(&T, &mut C) -> Result<Ordering, Diagnostic>,
) -> Result<Option<usize>, Diagnostic> {
    charge(2)?;
    let (mut start, mut end) = (0, values.len());
    while start < end {
        charge(5)?;
        let middle = start + (end - start) / 2;
        match compare(&values[middle], charge)? {
            Ordering::Less => start = middle + 1,
            Ordering::Greater => end = middle,
            Ordering::Equal => return Ok(Some(middle)),
        }
    }
    Ok(None)
}

impl LinkedSymbols {
    pub(crate) fn compare_owner_with_work(
        left: &ModuleIdentity,
        right: &ModuleIdentity,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Ordering, Diagnostic> {
        work::owner(left, right, charge)
    }

    pub(crate) fn compare_text_with_work(
        left: &str,
        right: &str,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Ordering, Diagnostic> {
        work::bytes(left.as_bytes(), right.as_bytes(), charge)
    }

    pub(crate) fn compare_key_with_work(
        left: &SymbolKey,
        right: &SymbolKey,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Ordering, Diagnostic> {
        work::key(left, right, charge)
    }

    /// Compare kind and authored components within an already matched owner.
    pub(crate) fn compare_key_name_with_work(
        left: &SymbolKey,
        right: &SymbolKey,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Ordering, Diagnostic> {
        charge(1)?;
        let order = left.kind.cmp(&right.kind);
        if order == Ordering::Equal {
            work::names(&left.name, &right.name, charge)
        } else {
            Ok(order)
        }
    }

    pub(crate) fn sort_with_work<T, C: FnMut(usize) -> Result<(), Diagnostic>>(
        values: &mut [T],
        charge: &mut C,
        compare: impl FnMut(&T, &T, &mut C) -> Result<Ordering, Diagnostic>,
    ) -> Result<(), Diagnostic> {
        work::sort_admitted(values, charge, compare)
    }

    pub(crate) const fn query_work_metadata_bytes() -> usize {
        WORKSPACE
    }

    pub(crate) fn spelling_with_work<'a>(
        &'a self,
        key: &SymbolKey,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<&'a str>, Diagnostic> {
        let Some(range) = self.module_range(&key.module, charge)? else {
            return Ok(None);
        };
        let index = find(&self.rows[range.clone()], charge, |row, charge| {
            Self::compare_key_name_with_work(&row.key, key, charge)
        })?
        .map(|index| range.start + index);
        match index {
            Some(index) => {
                charge(2)?;
                Ok(Some(self.rows[index].spelling.as_str()))
            }
            None => Ok(None),
        }
    }

    pub(crate) fn spelling_for_with_work<'a>(
        &'a self,
        owner: &ModuleIdentity,
        kind: SymbolKind,
        name: &str,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<&'a str>, Diagnostic> {
        let Some(range) = self.module_range(owner, charge)? else {
            return Ok(None);
        };
        let index = find(&self.rows[range.clone()], charge, |row, charge| {
            charge(2)?;
            let order = row.key.kind.cmp(&kind);
            if order != Ordering::Equal {
                return Ok(order);
            }
            if let Some(first) = row.key.name.first() {
                let order = work::bytes(first.as_bytes(), name.as_bytes(), charge)?;
                if order != Ordering::Equal {
                    return Ok(order);
                }
            }
            Ok(row.key.name.len().cmp(&1))
        })?
        .map(|index| range.start + index);
        match index {
            Some(index) => {
                charge(2)?;
                Ok(Some(self.rows[index].spelling.as_str()))
            }
            None => Ok(None),
        }
    }

    fn module_range(
        &self,
        owner: &ModuleIdentity,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<std::ops::Range<usize>>, Diagnostic> {
        let index = find(&self.by_module, charge, |range, charge| {
            charge(1)?;
            work::owner(&self.rows[range.start].key.module, owner, charge)
        })?;
        charge(3)?;
        Ok(index.map(|index| self.by_module[index].clone()))
    }

    pub(crate) fn key_with_work<'a>(
        &'a self,
        spelling: &str,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<&'a SymbolKey>, Diagnostic> {
        charge(2)?;
        const PREFIX: &[u8] = b"$rava_link$";
        if self.by_spelling.is_empty() || spelling.len() != PREFIX.len() + 16 {
            return Ok(None);
        }
        let bytes = spelling.as_bytes();
        for (index, expected) in PREFIX.iter().enumerate() {
            charge(3)?;
            if bytes[index] != *expected {
                return Ok(None);
            }
        }
        let mut ordinal = 0usize;
        for &byte in &bytes[PREFIX.len()..] {
            charge(7)?;
            if !byte.is_ascii_digit() {
                return Ok(None);
            }
            let Some(next) = ordinal
                .checked_mul(10)
                .and_then(|n| n.checked_add((byte - b'0') as usize))
            else {
                return Ok(None);
            };
            ordinal = next;
        }
        charge(4)?;
        let Some(&index) = self.by_spelling.get(ordinal) else {
            return Ok(None);
        };
        let row = &self.rows[index];
        if work::bytes(row.spelling.as_bytes(), bytes, charge)? == Ordering::Equal {
            Ok(Some(&row.key))
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests;
