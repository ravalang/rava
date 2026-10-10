//! Original family types retain one charged cursor through canonical export.
use super::*;

impl CheckedFunctionRef<'_> {
    pub(in crate::elaboration::checked_rows) fn canonical_type_with_work(
        &self,
        ty: &Ty,
        span: Span,
        retained_metadata: usize,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<AdmittedRowType, Diagnostic> {
        let mut budget = Budget::package(MAXIMUM, span, "checked-row type metadata bytes");
        budget.reserve(retained_metadata)?;
        budget.reserve(size_of::<AdmittedRowType>())?;
        charge(8)?;
        let origin = self.origin();
        let value = export::row_work::concept_result_admitted_with_work(
            self.checker,
            ty,
            &origin.declaration,
            &origin.rigids,
            span,
            &mut budget,
            charge,
        )?;
        Ok(AdmittedRowType {
            value,
            metadata_bytes: budget.used() - retained_metadata,
            peak_metadata_bytes: budget.peak() - retained_metadata,
        })
    }
}

#[cfg(test)]
mod tests;
