//! Only completed callable wrappers enter the private final vector destinations.
use super::*;

pub(in crate::elaboration::checked_rows) struct CallableCandidate {
    first_ordinal: usize,
    signatures: Vec<Signature>,
    slots: ImportedFunctionSlots,
    #[cfg(test)]
    metadata_bytes: usize,
    #[cfg(test)]
    peak_metadata_bytes: usize,
}
impl CallableCandidate {
    #[cfg(test)]
    pub(in crate::elaboration::checked_rows) fn first_ordinal(&self) -> usize {
        self.first_ordinal
    }
    pub(in crate::elaboration::checked_rows) fn signatures(&self) -> &[Signature] {
        &self.signatures
    }
    pub(in crate::elaboration::checked_rows) fn signature(
        &self,
        ordinal: usize,
    ) -> Option<&Signature> {
        ordinal
            .checked_sub(self.first_ordinal)
            .and_then(|index| self.signatures.get(index))
    }
    pub(in crate::elaboration::checked_rows) fn slots(&self) -> &ImportedFunctionSlots {
        &self.slots
    }
    #[cfg(test)]
    pub(in crate::elaboration::checked_rows) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    #[cfg(test)]
    pub(in crate::elaboration::checked_rows) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
    pub(in crate::elaboration::checked_rows) fn into_parts(
        self,
    ) -> (usize, Vec<Signature>, ImportedFunctionSlots) {
        (self.first_ordinal, self.signatures, self.slots)
    }
}

/// The collection admits all final destinations before the first conversion.
/// Its fixed construction workspace stays live until complete publication.
pub(in crate::elaboration::checked_rows) struct CallableCollection {
    value: CallableCandidate,
    end: usize,
    #[cfg(test)]
    before: usize,
    workspace: usize,
}
type Workspace<'a> = (
    AdmittedCallable,
    (Signature, ImportedFunctionSlot),
    CallableCandidate,
    Result<CallableCandidate, Diagnostic>,
    Result<(), Diagnostic>,
    &'a Signature,
    &'a ImportedFunctionSlot,
    &'a mut Budget,
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    [usize; 8],
);
impl CallableCollection {
    pub(in crate::elaboration::checked_rows) fn new(
        first: usize,
        count: usize,
        construction_workspace: usize,
        budget: &mut Budget,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Self, Diagnostic> {
        charge(5)?;
        let end = first.saturating_add(count);
        if end > rava_core::MAX_FUNCTIONS {
            return Err(crate::package::diagnostics::limit(
                "receiving function slots",
                rava_core::MAX_FUNCTIONS as u64,
                end as u64,
                Some(budget.span()),
            ));
        }
        #[cfg(test)]
        let before = budget.used();
        let workspace = size_of::<Workspace<'_>>().saturating_add(construction_workspace);
        budget.reserve(size_of::<Self>().saturating_add(workspace))?;
        let signatures = budget.vector(count)?;
        let entries = budget.vector(count)?;
        Ok(Self {
            value: CallableCandidate {
                first_ordinal: first,
                signatures,
                slots: ImportedFunctionSlots { entries },
                #[cfg(test)]
                metadata_bytes: 0,
                #[cfg(test)]
                peak_metadata_bytes: 0,
            },
            end,
            #[cfg(test)]
            before,
            workspace,
        })
    }
    /// Signature/slot descendants already belong to the same live Budget.
    /// The whole admitted wrapper overlaps both final inline destinations.
    pub(in crate::elaboration::checked_rows) fn push(
        &mut self,
        callable: AdmittedCallable,
        budget: &mut Budget,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        charge(8)?;
        let expected = self.value.first_ordinal + self.value.signatures.len();
        if callable.ordinal() != expected
            || expected >= self.end
            || self.value.signatures.len() != self.value.slots.entries.len()
        {
            return Err(invalid(
                "The receiving candidate keeps its complete sorted unique ordinal interval.",
                callable.slot.origin.declaration_span,
            ));
        }
        verify(&callable.signature, &callable.slot, charge)?;
        charge(4)?;
        let (signature, slot) = callable.into_parts();
        self.value.signatures.push(signature);
        self.value.slots.entries.push(slot);
        // The wrapper has moved into already admitted inline vector positions.
        // Every moved String/Vec/Box/shared reference remains under this ledger.
        budget.release(size_of::<AdmittedCallable>());
        Ok(())
    }
    pub(in crate::elaboration::checked_rows) fn finish(
        self,
        budget: &mut Budget,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<CallableCandidate, Diagnostic> {
        charge(6)?;
        if self.value.signatures.len() != self.end - self.value.first_ordinal
            || self.value.slots.entries.len() != self.value.signatures.len()
        {
            return Err(invalid(
                "A callable candidate publishes only its complete reserved interval.",
                budget.span(),
            ));
        }
        for (index, (signature, slot)) in self
            .value
            .signatures
            .iter()
            .zip(&self.value.slots.entries)
            .enumerate()
        {
            charge(4)?;
            if slot.ordinal != self.value.first_ordinal + index {
                return Err(invalid(
                    "Every receiving signature has its exact reserved bodyless ordinal.",
                    slot.origin.declaration_span,
                ));
            }
            verify(signature, slot, charge)?;
        }
        let Self {
            value,
            #[cfg(test)]
            before,
            workspace,
            end: _,
        } = self;
        budget.release(workspace + size_of::<Self>() - size_of::<CallableCandidate>());
        #[cfg(test)]
        let value = {
            let mut value = value;
            value.metadata_bytes = budget.used() - before;
            value.peak_metadata_bytes = budget.peak().saturating_sub(before);
            value
        };
        Ok(value)
    }
}
fn verify(
    signature: &Signature,
    slot: &ImportedFunctionSlot,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    charge(8 + 2 * signature.rigids.len())?;
    if signature.rigids != slot.origin.rigids
        || signature.generic_names.len() != signature.rigids.len()
        || signature.parameters.len() > rava_core::MAX_PARAMETERS
        || signature.effects & !((1u16 << rava_core::EFFECT_NAMES.len()) - 1) != 0
        || !matches!(
            (slot.origin.declaration.kind, slot.origin.derivation),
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
            "A candidate retains successful signatures, exact generic order and checked callable derivations.",
            slot.origin.declaration_span,
        ));
    }
    Ok(())
}
