//! Borrowed checked entry points used by public operations and source concepts.
use super::super::{index::CheckedRowIndex, *};
use super::CheckedMembersSelector;
use rava_core::source_ownership::SourceDerivation;
use rava_source::identity::{ModuleIdentity, SymbolKey, SymbolKind};

pub(in crate::elaboration::checked_rows) struct OperationRoots<'a> {
    pub(in crate::elaboration::checked_rows) entries: Vec<(&'a SymbolKey, SourceDerivation)>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
fn invalid(detail: &str, at: Span) -> Diagnostic {
    interface_concepts::reference_failure("checked semantic operation", detail, at)
}
fn belongs(owner: &ModuleIdentity, instance: &str) -> bool {
    matches!(owner, ModuleIdentity::Local { instance: actual, .. } if actual == instance)
}
impl<'a> OperationRoots<'a> {
    pub(in crate::elaboration::checked_rows) fn new(
        index: &'a CheckedRowIndex<'_, '_>,
        retained: usize,
        at: Span,
    ) -> Result<Self, Diagnostic> {
        let checker = index.view().checker();
        let calls = &checker.standard_intrinsics;
        let owners = calls
            .source_ownership()?
            .ok_or_else(|| invalid("Semantic operations need their original source owners.", at))?;
        let mut budget = Budget::package(MAXIMUM, at, "semantic operation metadata bytes");
        budget.reserve(retained)?;
        budget.reserve(size_of::<Self>())?;
        let count = index
            .public_operations()
            .count()
            .saturating_add(
                calls
                    .symbols
                    .values()
                    .filter(|o| {
                        o.public
                            && o.key.kind == SymbolKind::Members
                            && belongs(&o.key.module, index.instance().as_str())
                    })
                    .count(),
            )
            .saturating_add(
                checker
                    .concepts
                    .values()
                    .filter(|c| {
                        belongs(&c.declaration.module, index.instance().as_str())
                            && matches!(c.comparison, concepts::CheckedComparison::Selected(_))
                    })
                    .count(),
            );
        let mut entries = budget.vector(count)?;
        entries.extend(
            index
                .public_operations()
                .map(|(origin, derivation)| (&origin.key, derivation)),
        );
        let before_scratch = budget.used();
        budget.reserve(2 * size_of::<Vec<usize>>())?;
        let mut headers = budget.vector(checker.checked_headers.members.len())?;
        headers.extend(
            checker
                .checked_headers
                .members
                .iter()
                .map(|((file, name), header)| (*file, name.as_str(), header)),
        );
        // The source map and this vector share BTree's (FileId, authored name) order.
        let mut declarations = budget.vector(checker.module.members.len())?;
        declarations.extend(checker.module.members.iter());
        declarations.sort_unstable_by(|a, b| {
            (a.span.file(), a.name.as_str()).cmp(&(b.span.file(), b.name.as_str()))
        });
        for origin in calls.symbols.values().filter(|o| {
            o.public
                && o.key.kind == SymbolKind::Members
                && belongs(&o.key.module, index.instance().as_str())
        }) {
            let original = owners.declaration(&origin.key).ok_or_else(|| {
                invalid("Public members need their exact original declaration.", at)
            })?;
            let name = origin
                .key
                .name
                .first()
                .filter(|_| origin.key.name.len() == 1)
                .ok_or_else(|| {
                    invalid(
                        "Members need their complete authored name.",
                        original.declaration_span(),
                    )
                })?;
            let lookup = (original.snapshot().file(), name.as_str());
            let header = headers
                .binary_search_by(|(file, name, _)| (*file, *name).cmp(&lookup))
                .ok()
                .map(|i| headers[i].2)
                .ok_or_else(|| {
                    invalid(
                        "Public members need their successful checked header.",
                        original.declaration_span(),
                    )
                })?;
            let declaration = declarations
                .binary_search_by(|d| (d.span.file(), d.name.as_str()).cmp(&lookup))
                .ok()
                .map(|i| declarations[i])
                .ok_or_else(|| {
                    invalid(
                        "The members header needs its original source syntax.",
                        original.declaration_span(),
                    )
                })?;
            if header.declaration_span != original.declaration_span()
                || declaration.span != original.declaration_span()
                || header.name_span != declaration.name_span
            {
                return Err(invalid(
                    "The checked members selector must match its original declaration and function.",
                    original.declaration_span(),
                ));
            }
            match (&declaration.selector, &header.selector) {
                (
                    ast::MembersSelector::Function(name),
                    CheckedMembersSelector::Function { function, .. },
                ) => {
                    if checker.names.get(name) != Some(function) {
                        return Err(invalid(
                            "The members selector must match its declared function.",
                            header.declaration_span,
                        ));
                    }
                    let (key, _) = checked_function(checker, *function, header.declaration_span)?;
                    if belongs(&key.module, index.instance().as_str()) {
                        if index.function(key, &SourceDerivation::Body).is_none() {
                            return Err(invalid(
                                "The members selector needs its exact row-owned body.",
                                header.declaration_span,
                            ));
                        }
                        entries.push((key, SourceDerivation::Body));
                    }
                }
                (
                    ast::MembersSelector::Field(written),
                    CheckedMembersSelector::Field { name, collection },
                ) if written == name => {
                    let fields =
                        checker.source_fields(&header.subject, declaration.selector_span)?;
                    if !fields
                        .iter()
                        .any(|(field, ty, _)| field == name && ty == collection)
                    {
                        return Err(invalid(
                            "The members field must retain its checked collection type.",
                            header.declaration_span,
                        ));
                    }
                }
                _ => {
                    return Err(invalid(
                        "The members selector must match its original source form.",
                        header.declaration_span,
                    ));
                }
            }
        }
        for concept in checker
            .concepts
            .values()
            .filter(|c| belongs(&c.declaration.module, index.instance().as_str()))
        {
            let concepts::CheckedComparison::Selected(selected) = &concept.comparison else {
                continue;
            };
            let (key, _) = checked_function(checker, selected.function_index, selected.key_span)?;
            if key != &selected.function {
                return Err(invalid(
                    "The selected comparison must retain its exact checked function identity.",
                    selected.key_span,
                ));
            }
            if belongs(&key.module, index.instance().as_str()) {
                if index.function(key, &SourceDerivation::Body).is_none() {
                    return Err(invalid(
                        "The comparison key needs its exact row-owned body.",
                        selected.key_span,
                    ));
                }
                entries.push((key, SourceDerivation::Body));
            }
        }
        drop(declarations);
        drop(headers);
        budget.release(budget.used() - before_scratch);
        entries.sort_unstable_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(&b.1)));
        if entries
            .windows(2)
            .any(|p| p[0].0 == p[1].0 && p[0].1 != p[1].1)
        {
            return Err(invalid(
                "One semantic operation needs one original derivation.",
                at,
            ));
        }
        entries.dedup_by(|a, b| a == b);
        Ok(Self {
            entries,
            metadata_bytes: budget.used() - retained,
            peak_metadata_bytes: budget.peak() - retained,
        })
    }
    pub(in crate::elaboration::checked_rows) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(in crate::elaboration::checked_rows) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}
pub(super) fn checked_function<'a>(
    checker: &'a Checker<'_>,
    ordinal: usize,
    at: Span,
) -> Result<(&'a SymbolKey, super::slots::CheckedCallable<'a>), Diagnostic> {
    let callable = CheckedRowView::new(checker).callable(ordinal, at)?;
    let origin = callable.origin;
    if origin.declaration.kind != SymbolKind::Function
        || origin.derivation != SourceDerivation::Body
        || (checker.imported_functions.get(ordinal).is_none()
            && checker.functions[ordinal]
                .as_ref()
                .is_none_or(|function| checker.names.get(&function.name) != Some(&ordinal)))
    {
        return Err(invalid(
            "The semantic selector must retain its original checked function identity.",
            at,
        ));
    }
    Ok((&origin.declaration, callable))
}
