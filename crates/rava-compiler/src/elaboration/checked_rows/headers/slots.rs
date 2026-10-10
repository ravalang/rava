//! Receiving callable slots whose implementations remain in completed source rows.
use super::super::{
    storage::RetainedSize,
    store::{CheckedRowStore, StoredFamilyId},
    *,
};
use rava_core::source_ownership::SourceDerivation;
use rava_source::identity::SymbolKind;
use source_origins::CheckedOrigin;

mod admitted;
pub(in crate::elaboration::checked_rows) use admitted::{
    AdmittedCallable, CallableCandidate, CallableCollection, PreparedRepresentative,
    admit_prepared_callable, construction_workspace_bytes, copied_text, prepare_representative,
};
#[cfg(test)]
pub(in crate::elaboration::checked_rows) use admitted::{admit_callable, representative};

#[derive(Clone, Default)]
pub(in crate::elaboration) struct ImportedFunctionSlots {
    entries: Vec<ImportedFunctionSlot>,
}
#[derive(Clone)]
pub(in crate::elaboration) struct ImportedFunctionSlot {
    ordinal: usize,
    family: StoredFamilyId,
    origin: CheckedOrigin,
}
impl ImportedFunctionSlot {
    pub(in crate::elaboration) fn family(&self) -> &StoredFamilyId {
        &self.family
    }
    pub(in crate::elaboration) fn origin(&self) -> &CheckedOrigin {
        &self.origin
    }
}
pub(in crate::elaboration) struct CheckedCallable<'a> {
    pub(in crate::elaboration) signature: &'a Signature,
    pub(in crate::elaboration) origin: &'a CheckedOrigin,
    #[cfg(test)]
    pub(in crate::elaboration) span: Span,
}
fn invalid(detail: &str, at: Span) -> Diagnostic {
    interface_concepts::reference_failure("imported checked callable", detail, at)
}
fn original(checker: &Checker<'_>, origin: &CheckedOrigin, at: Span) -> Result<(), Diagnostic> {
    let declaration = checker
        .standard_intrinsics
        .source_ownership()?
        .and_then(|table| table.declaration(&origin.declaration))
        .ok_or_else(|| {
            invalid(
                "The callable needs its exact admitted original declaration.",
                at,
            )
        })?;
    if declaration.declaration_span() != origin.declaration_span
        || declaration.snapshot().file() != origin.source.file
        || declaration.snapshot().revision() != origin.source.revision
        || declaration.content_digest() != origin.source.content_digest
    {
        return Err(invalid(
            "The callable must retain its original snapshot and declaration range.",
            at,
        ));
    }
    Ok(())
}
impl ImportedFunctionSlots {
    pub(in crate::elaboration::checked_rows) fn get(
        &self,
        ordinal: usize,
    ) -> Option<&ImportedFunctionSlot> {
        self.entries
            .binary_search_by_key(&ordinal, |slot| slot.ordinal)
            .ok()
            .map(|i| &self.entries[i])
    }
    /// Checks the receiving owner. The installer separately binds each family to the live store.
    pub(in crate::elaboration::checked_rows) fn validate(
        &self,
        checker: &Checker<'_>,
        at: Span,
    ) -> Result<(), Diagnostic> {
        if self.entries.len() > rava_core::MAX_FUNCTIONS {
            return Err(crate::package::diagnostics::limit(
                "imported function slots",
                rava_core::MAX_FUNCTIONS as u64,
                self.entries.len() as u64,
                Some(at),
            ));
        }
        if self
            .entries
            .windows(2)
            .any(|slots| slots[0].ordinal >= slots[1].ordinal)
        {
            return Err(invalid(
                "Imported function ordinals must be sorted and unique.",
                at,
            ));
        }
        for slot in &self.entries {
            let origin = &slot.origin;
            let signature = checker
                .signatures
                .get(slot.ordinal)
                .and_then(|s| s.as_ref().ok())
                .ok_or_else(|| {
                    invalid(
                        "An imported slot needs its successful receiving signature.",
                        origin.declaration_span,
                    )
                })?;
            if slot.ordinal >= rava_core::MAX_FUNCTIONS
                || !matches!(checker.functions.get(slot.ordinal), Some(None))
                || signature.rigids != origin.rigids
                || signature.generic_names.len() != origin.rigids.len()
                || origin
                    .rigids
                    .iter()
                    .enumerate()
                    .any(|(i, rigid)| origin.rigids[..i].contains(rigid))
                || !matches!(
                    (origin.declaration.kind, origin.derivation),
                    (
                        SymbolKind::Function | SymbolKind::Rule,
                        SourceDerivation::Body
                    ) | (
                        SymbolKind::Constant,
                        SourceDerivation::SourceLowering { ordinal: 0 }
                    )
                )
            {
                return Err(invalid(
                    "An imported slot needs a distinct bodyless ordinal and its exact receiving generic order.",
                    origin.declaration_span,
                ));
            }
            original(checker, origin, origin.declaration_span)?;
        }
        Ok(())
    }
    /// Validation allocates nothing. Both the receiving row and the store stay caller-retained.
    pub(in crate::elaboration::checked_rows) fn validate_families(
        &self,
        checker: &Checker<'_>,
        store: &CheckedRowStore<'_>,
        at: Span,
    ) -> Result<(), Diagnostic> {
        self.validate(checker, at)?;
        for slot in &self.entries {
            let member = store.members(&slot.family, at)?.first().ok_or_else(|| {
                invalid(
                    "An imported callable needs a completed implementation family.",
                    at,
                )
            })?;
            let member = store.function(member, at)?;
            let expected = member.origin();
            let actual = &slot.origin;
            let signature = checker.signatures[slot.ordinal]
                .as_ref()
                .expect("validated receiving signature");
            if actual.declaration != expected.declaration
                || actual.source != expected.source
                || actual.declaration_span != expected.declaration_span
                || actual.derivation != expected.derivation
                || signature.generic_names != member.function().signature.generic_names
                || !Arc::ptr_eq(&signature.origins, &member.function().signature.origins)
            {
                return Err(invalid(
                    "An imported callable must use its completed family's exact representative origin and generic declaration.",
                    actual.declaration_span,
                ));
            }
        }
        Ok(())
    }
    pub(in crate::elaboration::checked_rows) fn add_storage(
        &self,
        size: &mut RetainedSize<'_>,
    ) -> Result<(), Diagnostic> {
        size.vector(&self.entries)?;
        for ImportedFunctionSlot {
            ordinal: _,
            family: _,
            origin,
        } in &self.entries
        {
            // The inline handle belongs to this vector; its shared token belongs to the live store.
            super::super::typed_storage::add_origin(origin, size)?;
        }
        Ok(())
    }
    pub(in crate::elaboration::checked_rows) fn credit_external_origins(
        &self,
        checker: &Checker<'_>,
        store: &CheckedRowStore<'_>,
        size: &mut RetainedSize<'_>,
    ) -> Result<(), Diagnostic> {
        self.validate_families(checker, store, size.span())?;
        for slot in &self.entries {
            let signature = checker.signatures[slot.ordinal]
                .as_ref()
                .expect("validated receiving signature");
            size.external_shared(&signature.origins)?;
        }
        Ok(())
    }
}
impl<'a, 'm> CheckedRowView<'a, 'm> {
    pub(in crate::elaboration) fn imported_function(
        self,
        ordinal: usize,
    ) -> Option<&'a ImportedFunctionSlot> {
        self.checker().imported_functions.get(ordinal)
    }
    pub(in crate::elaboration) fn callable(
        self,
        ordinal: usize,
        at: Span,
    ) -> Result<CheckedCallable<'a>, Diagnostic> {
        let checker = self.checker();
        let (signature, origin, _span) = if let Some(slot) = self.imported_function(ordinal) {
            let signature = checker
                .signatures
                .get(ordinal)
                .and_then(|s| s.as_ref().ok())
                .ok_or_else(|| {
                    invalid(
                        "The imported callable needs its successful receiving signature.",
                        at,
                    )
                })?;
            if !matches!(checker.functions.get(ordinal), Some(None)) {
                return Err(invalid(
                    "An imported callable keeps its implementation in the completed family.",
                    at,
                ));
            }
            (signature, &slot.origin, slot.origin.declaration_span)
        } else {
            let function = checker
                .functions
                .get(ordinal)
                .and_then(Option::as_ref)
                .ok_or_else(|| invalid("The local callable needs its checked body.", at))?;
            let origin = function
                .source_origin
                .as_ref()
                .ok_or_else(|| invalid("The callable needs its original declaration owner.", at))?;
            (&function.signature, origin, function.span)
        };
        if signature.rigids != origin.rigids || signature.generic_names.len() != origin.rigids.len()
        {
            return Err(invalid(
                "The callable needs its complete receiving generic order.",
                at,
            ));
        }
        original(checker, origin, at)?;
        Ok(CheckedCallable {
            signature,
            origin,
            #[cfg(test)]
            span: _span,
        })
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(in crate::elaboration::checked_rows) fn install_for_test(
    checker: &mut Checker<'_>,
    store: &CheckedRowStore<'_>,
    family: StoredFamilyId,
    ordinal: usize,
    at: Span,
) {
    let member = store
        .function(&store.members(&family, at).unwrap()[0], at)
        .unwrap();
    checker.signatures[ordinal] = Ok(member.function().signature.clone());
    checker.functions[ordinal] = None;
    checker
        .imported_functions
        .entries
        .push(ImportedFunctionSlot {
            ordinal,
            family,
            origin: member.origin().clone(),
        });
    checker
        .imported_functions
        .entries
        .sort_by_key(|slot| slot.ordinal);
    checker
        .imported_functions
        .validate_families(checker, store, at)
        .unwrap();
}
