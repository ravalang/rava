//! Common semantic forms and the finite private validation identity closure.
use super::super::projection::{AdmittedHeader, HeaderKind};
use super::*;
use crate::elaboration::checked_rows::{
    index::{CheckedFunctionRef, CheckedRowIndex},
    store::{StoredFamilyId, StoredFunction},
};
use rava_source::identity::SymbolKind;
use std::collections::BTreeSet;
mod walk;

pub(super) struct PreparedHeader<'a> {
    pub(super) key: &'a SymbolKey,
    inventory: Inventory,
    common: bool,
    required: bool,
    pub(super) form: Option<AdmittedHeader<'a>>,
    pub(super) family: Option<StoredFamilyId>,
    pub(super) borrowed: Option<&'a BTreeSet<String>>,
}
#[derive(Clone, Copy)]
enum Inventory {
    Local(usize),
    Standard,
}
const WORKSPACE: usize = 2 * size_of::<Vec<usize>>()
    + size_of::<AdmittedHeader<'static>>()
    + size_of::<Option<StoredFamilyId>>()
    + size_of::<Option<&'static BTreeSet<String>>>()
    + size_of::<CommonHeaderInventory<'static>>()
    + size_of::<StandardHeaderInventory<'static>>()
    + 2 * size_of::<CheckedFunctionRef<'static>>()
    + size_of::<CheckedRowIndex<'static, 'static>>()
    + 12 * size_of::<usize>()
    + CheckedRowStore::function_query_workspace_bytes()
    + CheckedRowStore::family_query_workspace_bytes();

pub(super) fn prepare<'s>(
    store: &'s CheckedRowStore<'_>,
    completed: &[(&Digest, &StoredDependencyId)],
    inventories: &[CommonHeaderInventory<'s>],
    standard: Option<(&StoredStandardId, &StandardHeaderInventory<'s>)>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<Vec<PreparedHeader<'s>>, Diagnostic> {
    let at = budget.span();
    budget.reserve(WORKSPACE)?;
    let count = inventories
        .iter()
        .fold(0usize, |n, h| n.saturating_add(h.declarations().len()))
        .saturating_add(standard.map_or(0, |(_, h)| h.declarations().len()));
    let mut entries = budget.vector(count)?;
    for (inventory, headers) in inventories.iter().enumerate() {
        for header in headers.declarations() {
            work.step(1)?;
            entries.push(PreparedHeader {
                key: header.key(),
                inventory: Inventory::Local(inventory),
                common: false,
                required: false,
                form: None,
                family: None,
                borrowed: None,
            });
        }
    }
    if let Some((_, headers)) = standard {
        for header in headers.declarations() {
            work.step(1)?;
            entries.push(PreparedHeader {
                key: header.key(),
                inventory: Inventory::Standard,
                common: false,
                required: false,
                form: None,
                family: None,
                borrowed: None,
            });
        }
    }
    work::sort(&mut entries, |a, b| work.compare_keys(a.key, b.key))?;
    let pending_bytes = budget.used();
    let mut pending = budget.vector(entries.len())?;
    for (_, dependency) in completed {
        for module in store.common(dependency, at)?.modules() {
            for key in module.declarations() {
                let index = find(&entries, key, work, at)?;
                entries[index].common = true;
                require(&mut entries, &mut pending, index);
            }
        }
    }
    if let Some((id, _)) = standard {
        for module in store.standard_common(id, at)?.modules() {
            for key in module.declarations() {
                let index = find(&entries, key, work, at)?;
                entries[index].common = true;
                require(&mut entries, &mut pending, index);
            }
        }
    }
    // The completed store is the operation authority. Private declarations that
    // have no semantic family remain names in the original routing inventory.
    for index in 0..entries.len() {
        let key = entries[index].key;
        if matches!(
            key.kind,
            SymbolKind::Function | SymbolKind::Rule | SymbolKind::Constant
        ) {
            work.step(1)?;
            let (family, borrowed) = match entries[index].inventory {
                Inventory::Local(inventory) => {
                    let dependency = completed[inventory].1;
                    let family = store.family_with_work(
                        dependency,
                        key,
                        at,
                        budget.used() - store.metadata_bytes(),
                        &mut |count| work.step(count),
                    )?;
                    let borrowed = family
                        .as_ref()
                        .map(|family| validate_family(store, dependency, key, family, work, at))
                        .transpose()?;
                    (family, borrowed)
                }
                Inventory::Standard => {
                    let (id, headers) = standard.expect("retained Standard inventory");
                    let family = store
                        .standard_family_with_work(
                            id,
                            key,
                            at,
                            budget.used() - store.metadata_bytes(),
                            &mut |count| work.step(count),
                        )?
                        .ok_or_else(|| {
                            invalid(
                                "A Standard callable header needs its concrete singleton family.",
                                at,
                            )
                        })?;
                    let borrowed =
                        validate_standard_family(store, id, headers, key, &family, work, at)?;
                    (Some(family), Some(borrowed))
                }
            };
            if let Some(family) = family {
                // The entry's Option already admits the destination header;
                // retain the constructor's temporary header through this move.
                budget.reserve(size_of::<StoredFamilyId>())?;
                entries[index].family = Some(family);
                entries[index].borrowed = borrowed;
                budget.release(size_of::<StoredFamilyId>());
                require(&mut entries, &mut pending, index);
            }
        }
    }
    while let Some(index) = pending.pop() {
        work.step(1)?;
        let entry = &entries[index];
        let form = match entry.inventory {
            Inventory::Local(inventory) => {
                let headers = &inventories[inventory];
                headers.project_with_work(entry.key, at, budget.used(), &mut |n| work.step(n))?
            }
            Inventory::Standard => {
                let headers = standard.expect("retained Standard inventory").1;
                headers.project_with_work(entry.key, at, budget.used(), &mut |n| work.step(n))?
            }
        };
        budget.reserve(form.peak_metadata_bytes())?;
        budget.release(form.peak_metadata_bytes() - form.metadata_bytes());
        if !entry.common
            && entry.family.is_none()
            && let Inventory::Local(inventory) = entry.inventory
        {
            compare_private_rule(store, completed[inventory].1, &form, budget, work)?;
        }
        walk::header(&form, budget, work, |reference, work| {
            let index = find(&entries, reference.key(), work, at)?;
            match reference {
                walk::Reference::Rule(..) => {
                    if entries[index].key.kind != SymbolKind::Rule {
                        return Err(invalid(
                            "A validation identity needs its checked rule declaration.",
                            at,
                        ));
                    }
                    require(&mut entries, &mut pending, index);
                }
                walk::Reference::Nominal(..) => {
                    if !entries[index].common {
                        return Err(invalid(
                            "A named imported type must belong to the compared common closure.",
                            at,
                        ));
                    }
                }
                walk::Reference::Operation(_) => {
                    if entries[index].family.is_none() {
                        return Err(invalid(
                            "A selected operation needs its completed implementation family.",
                            at,
                        ));
                    }
                }
            }
            Ok(())
        })?;
        entries[index].form = Some(form);
        budget.release(size_of::<AdmittedHeader<'_>>());
    }
    let pending_storage = pending.capacity() * size_of::<usize>();
    drop(pending);
    budget.release(pending_storage);
    debug_assert!(budget.used() >= pending_bytes);
    // Every newly reached rule is now available, so fingerprint and nominal
    // arity joins can borrow all retained forms without holding mutable indexes.
    for entry in &entries {
        if let Some(form) = &entry.form {
            walk::validate(form, &entries, budget, work)?;
        }
    }
    budget.release(WORKSPACE);
    Ok(entries)
}

pub(super) fn validate_standard_family<'s>(
    store: &'s CheckedRowStore<'_>,
    id: &StoredStandardId,
    headers: &StandardHeaderInventory<'_>,
    key: &SymbolKey,
    family: &StoredFamilyId,
    work: &mut Work,
    at: Span,
) -> Result<&'s BTreeSet<String>, Diagnostic> {
    work.step(1)?;
    let members = store.members(family, at)?;
    if members.len() != 1 {
        return Err(invalid(
            "A Standard operation needs one checked implementation.",
            at,
        ));
    }
    let member = checked_member(store, &members[0], work, at)?;
    let origin = member.origin();
    work.keys(&origin.declaration, key)?;
    let header = headers
        .get_with_work(key, &mut |n| work.step(n))?
        .ok_or_else(|| {
            invalid(
                "A Standard family needs its original checked declaration.",
                at,
            )
        })?;
    store.standard_common(id, at)?;
    let source = super::standard::source_module(headers, &key.module, work, at)?;
    work.step(origin.source.content_digest.len() + source.content_digest().len())?;
    if &origin.declaration != key
        || origin.declaration_span != header.declaration_span()
        || origin.source.file != source.snapshot().file()
        || origin.source.revision != source.snapshot().revision()
        || origin.source.content_digest != source.content_digest()
        || !matches!(
            origin.derivation,
            rava_core::source_ownership::SourceDerivation::Body
                | rava_core::source_ownership::SourceDerivation::SourceLowering { ordinal: 0 }
        )
    {
        return Err(invalid(
            "Every Standard singleton needs its exact original key, source and derivation.",
            at,
        ));
    }
    let borrowed = borrowed_parameters(member, work)?;
    for label in borrowed {
        work.step(1 + label.len())?;
    }
    Ok(borrowed)
}
fn require(entries: &mut [PreparedHeader<'_>], pending: &mut Vec<usize>, index: usize) {
    if !entries[index].required {
        entries[index].required = true;
        pending.push(index);
    }
}
fn find(
    entries: &[PreparedHeader<'_>],
    key: &SymbolKey,
    work: &mut Work,
    at: Span,
) -> Result<usize, Diagnostic> {
    work::find(entries, |entry| {
        work.keys(entry.key, key)?;
        Ok(entry.key.cmp(key))
    })?
    .ok_or_else(|| {
        invalid(
            "Every imported semantic identity needs its exact completed original.",
            at,
        )
    })
}
fn clipped(value: &str, maximum: usize) -> &str {
    let mut end = value.len().min(maximum);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}
pub(super) fn compare_private_rule(
    store: &CheckedRowStore<'_>,
    dependency: &StoredDependencyId,
    first: &AdmittedHeader<'_>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<(), Diagnostic> {
    let at = first.declaration_span();
    let HeaderKind::Rule(a) = first.kind() else {
        return Err(invalid(
            "Only a reached private rule may add an identity-only header.",
            at,
        ));
    };
    let rows = store.dependency_rows(dependency, at)?;
    for row in &rows[1..] {
        work.step(1)?;
        let before = budget.used();
        let headers = store.row_headers(row, at, budget.used() - store.metadata_bytes())?;
        budget.reserve(headers.peak_metadata_bytes())?;
        budget.release(headers.peak_metadata_bytes() - headers.metadata_bytes());
        let other =
            headers.project_with_work(first.key(), at, budget.used(), &mut |n| work.step(n))?;
        budget.reserve(other.peak_metadata_bytes())?;
        budget.release(other.peak_metadata_bytes() - other.metadata_bytes());
        let HeaderKind::Rule(b) = other.kind() else {
            return Err(invalid(
                "Every alternative needs this same original rule kind.",
                other.declaration_span(),
            ));
        };
        let same_subject = walk::equal(&a.subject, &b.subject, budget, work)?;
        work.step(a.fingerprint.len() + b.fingerprint.len())?;
        if a.fingerprint != b.fingerprint || !same_subject {
            budget.reserve(32 * 1024)?;
            let left = store.row(&rows[0], at)?;
            let right = store.row(row, at)?;
            let (component, expected, observed) = if same_subject {
                ("validation rule definition", a.fingerprint, b.fingerprint)
            } else {
                (
                    "validation rule subject",
                    "the common checked subject",
                    "a different checked subject",
                )
            };
            return Err(crate::package::diagnostics::interface_mismatch(
                clipped(
                    first
                        .key()
                        .name
                        .last()
                        .map(String::as_str)
                        .unwrap_or("rule"),
                    512,
                ),
                clipped(left.row_name().unwrap_or("fixed source"), 128),
                clipped(right.row_name().unwrap_or("fixed source"), 128),
                component,
                expected,
                observed,
                at,
                other.declaration_span(),
            ));
        }
        drop(other);
        drop(headers);
        budget.release(budget.used() - before);
    }
    Ok(())
}

pub(super) fn validate_family<'s>(
    store: &'s CheckedRowStore<'_>,
    dependency: &StoredDependencyId,
    key: &SymbolKey,
    family: &StoredFamilyId,
    work: &mut Work,
    at: Span,
) -> Result<&'s BTreeSet<String>, Diagnostic> {
    work.step(2)?;
    let members = store.members(family, at)?;
    let rows = store.dependency_rows(dependency, at)?;
    if members.is_empty() || members.len() != rows.len() {
        return Err(invalid(
            "A prepared operation needs every completed implementation row.",
            at,
        ));
    }
    let first = checked_member(store, &members[0], work, at)?;
    let borrowed = borrowed_parameters(first, work)?;
    for (member, row) in members.iter().zip(rows) {
        work.step(2)?;
        let member = checked_member(store, member, work, at)?;
        let expected = store.row(row, at)?;
        work.keys(&member.origin().declaration, key)?;
        if &member.origin().declaration != key
            || !std::ptr::eq(expected.view().checker(), member.view().checker())
        {
            return Err(invalid(
                "Every prepared family member needs its exact checked key and row.",
                at,
            ));
        }
        if expected.function_with_work(key, &member.origin().derivation, &mut |count| {
            work.step(count)
        })? != Some(member)
        {
            return Err(invalid(
                "Every prepared family member needs its exact checked key and row.",
                at,
            ));
        }
        let actual = borrowed_parameters(member, work)?;
        work.step(borrowed.len() + actual.len())?;
        if borrowed.len() != actual.len() {
            return Err(invalid(
                "A prepared family needs its agreed borrowing labels.",
                at,
            ));
        }
        for (left, right) in borrowed.iter().zip(actual) {
            work.step(left.len() + right.len())?;
            if left != right {
                return Err(invalid(
                    "A prepared family needs its agreed borrowing labels.",
                    at,
                ));
            }
        }
    }
    Ok(borrowed)
}

fn checked_member<'s>(
    store: &'s CheckedRowStore<'_>,
    member: &StoredFunction,
    work: &mut Work,
    at: Span,
) -> Result<CheckedFunctionRef<'s>, Diagnostic> {
    store.function_with_work(member, at, &mut |count| work.step(count))
}

fn borrowed_parameters<'s>(
    member: CheckedFunctionRef<'s>,
    work: &mut Work,
) -> Result<&'s BTreeSet<String>, Diagnostic> {
    work.tree_name_lookup(
        member.view().checker().borrowed_parameters.len(),
        &member.function().name,
    )?;
    member.borrowed_parameters()
}
