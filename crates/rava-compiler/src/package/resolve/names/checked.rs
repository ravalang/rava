//! Checked namespaces retain one owned entry per original top-level name.
use super::*;
use crate::elaboration::checked_rows::headers::CommonHeaderRef;
use std::{cmp::Ordering, mem::size_of};

#[derive(Clone)]
pub(super) struct Name {
    pub(super) category: &'static str,
    pub(super) text: String,
    pub(super) kind: SymbolKind,
    pub(super) span: Span,
    pub(super) public: bool,
    ordinal: usize,
}

// Constructor/sort/query frames coexist with the returned namespace owner.
pub(in crate::package::resolve) const WORKSPACE: usize = size_of::<(
    Symbols,
    Name,
    Vec<Name>,
    std::slice::Windows<'static, Name>,
    [&'static Name; 3],
    [&'static str; 4],
    [usize; 12],
    [Ordering; 3],
    &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Result<(), Diagnostic>,
    Result<Option<&'static Name>, Diagnostic>,
)>();

impl Symbols {
    pub(in crate::package::resolve) const fn checked_work_metadata_bytes() -> usize {
        WORKSPACE
    }
    pub(in crate::package::resolve) fn checked<'view, 'store: 'view>(
        headers: impl ExactSizeIterator<Item = &'view CommonHeaderRef<'store>>,
        at: Span,
        mut charge: impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Self, Diagnostic> {
        let mut symbols = Self::default();
        charge(headers.len().saturating_add(1))?;
        let mut names = Vec::new();
        names.try_reserve_exact(headers.len()).map_err(|_| {
            invalid(
                at,
                "The host could not reserve the checked source namespace.",
            )
        })?;
        for (ordinal, header) in headers.enumerate() {
            charge(8)?;
            let key = header.key();
            let category = match key.kind {
                SymbolKind::Record | SymbolKind::Variant | SymbolKind::Alias => "type",
                SymbolKind::Function | SymbolKind::Constant => "value",
                SymbolKind::Rule => "rule",
                SymbolKind::Noun | SymbolKind::Members => continue,
                _ => {
                    return Err(invalid(
                        at,
                        "A checked source namespace needs original top-level headers.",
                    ));
                }
            };
            let [name] = key.name.as_slice() else {
                return Err(invalid(
                    at,
                    "A checked top-level header needs its exact authored name.",
                ));
            };
            charge(
                name.len()
                    .saturating_add(size_of::<Name>() / size_of::<usize>()),
            )?;
            names.push(Name {
                category,
                text: name.clone(),
                kind: key.kind,
                span: header.name_span(),
                public: header.public(),
                ordinal,
            });
            if key.kind == SymbolKind::Variant {
                let mut cases = header.cases();
                loop {
                    charge(1)?;
                    let Some((case, _)) = cases.next() else {
                        break;
                    };
                    charge(
                        tree_work(symbols.cases.len(), case.len())
                            .saturating_add(case.len())
                            .saturating_add(name.len())
                            .saturating_add(1),
                    )?;
                    let owners = symbols.cases.entry(case.into()).or_default();
                    if owners.len() == owners.capacity() {
                        charge(owners.len().saturating_mul(3).saturating_add(1))?;
                    }
                    owners.push(name.clone());
                }
            }
        }
        finish(&mut names, &mut charge)?;
        symbols.checked = Some(names);
        Ok(symbols)
    }
    pub(super) fn checked_name(
        &self,
        category: &str,
        text: &str,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<&Name>, Diagnostic> {
        let Some(names) = &self.checked else {
            return Ok(None);
        };
        charge(2)?;
        let (mut start, mut end) = (0, names.len());
        while start < end {
            charge(6)?;
            let middle = start + (end - start) / 2;
            let name = &names[middle];
            let order =
                local::LinkedSymbols::compare_text_with_work(name.category, category, charge)?;
            let order = if order == Ordering::Equal {
                local::LinkedSymbols::compare_text_with_work(&name.text, text, charge)?
            } else {
                order
            };
            match order {
                Ordering::Less => start = middle + 1,
                Ordering::Greater => end = middle,
                Ordering::Equal => return Ok(Some(name)),
            }
        }
        Ok(None)
    }
    pub(in crate::package::resolve) fn retained_bytes(&self) -> usize {
        use super::super::storage::tree;
        if let Some(names) = &self.checked {
            return names.capacity() * size_of::<Name>()
                + names.iter().map(|name| name.text.capacity()).sum::<usize>()
                + tree::<String, Vec<String>>(self.cases.len())
                + self
                    .cases
                    .iter()
                    .map(|(case, owners)| {
                        case.capacity()
                            + owners.capacity() * size_of::<String>()
                            + owners.iter().map(String::capacity).sum::<usize>()
                    })
                    .sum::<usize>();
        }
        tree::<String, ()>(self.types.len())
            + tree::<String, ()>(self.values.len())
            + tree::<String, ()>(self.rules.len())
            + tree::<String, ()>(self.public.len())
            + tree::<(String, String), SymbolKind>(self.kinds.len())
            + tree::<(String, String), Span>(self.origins.len())
            + tree::<String, Vec<String>>(self.cases.len())
            + self
                .types
                .iter()
                .chain(&self.values)
                .chain(&self.rules)
                .chain(&self.public)
                .map(String::capacity)
                .sum::<usize>()
            + self
                .kinds
                .keys()
                .chain(self.origins.keys())
                .map(|(category, name)| category.capacity() + name.capacity())
                .sum::<usize>()
            + self
                .cases
                .iter()
                .map(|(case, owners)| {
                    case.capacity()
                        + owners.capacity() * size_of::<String>()
                        + owners.iter().map(String::capacity).sum::<usize>()
                })
                .sum::<usize>()
    }
}
fn finish(
    names: &mut [Name],
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    local::LinkedSymbols::sort_with_work(names, charge, |a, b, charge| {
        let category =
            local::LinkedSymbols::compare_text_with_work(a.category, b.category, charge)?;
        if category != Ordering::Equal {
            return Ok(category);
        }
        let order = local::LinkedSymbols::compare_text_with_work(&a.text, &b.text, charge)?;
        if order != Ordering::Equal {
            return Ok(order);
        }
        charge(1)?;
        Ok(a.ordinal.cmp(&b.ordinal))
    })?;
    let mut duplicate: Option<(usize, Span)> = None;
    for pair in names.windows(2) {
        charge(4)?;
        if local::LinkedSymbols::compare_text_with_work(pair[0].category, pair[1].category, charge)?
            == Ordering::Equal
            && local::LinkedSymbols::compare_text_with_work(&pair[0].text, &pair[1].text, charge)?
                == Ordering::Equal
            && duplicate.is_none_or(|(ordinal, _)| pair[1].ordinal < ordinal)
        {
            duplicate = Some((pair[1].ordinal, pair[1].span));
        }
    }
    if let Some((_, at)) = duplicate {
        return Err(invalid(
            at,
            "A checked source namespace needs unique original names in each category.",
        ));
    }
    Ok(())
}
fn tree_work(count: usize, query: usize) -> usize {
    crate::package::interface::admission::btree_comparisons(count)
        .saturating_mul(2usize.saturating_mul(query.saturating_add(2)))
        .saturating_add(1)
}
fn invalid(at: Span, detail: &str) -> Diagnostic {
    crate::elaboration::interface_concepts::reference_failure(
        "checked source namespace",
        detail,
        at,
    )
}

#[cfg(test)]
mod tests;
