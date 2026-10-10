//! Exact retained-body searches charge each inspected key prefix.
use super::*;
use crate::package::local::LinkedSymbols;
use std::cmp::Ordering;

pub(in crate::elaboration::checked_rows) const fn workspace_bytes() -> usize {
    size_of::<CheckedRowIndex<'static, 'static>>()
        + size_of::<CheckedFunctionRef<'static>>()
        + 4 * size_of::<&'static CheckedOrigin>()
        + size_of::<&'static [usize]>()
        + size_of::<&mut dyn FnMut(usize) -> Result<(), Diagnostic>>()
        + size_of::<Result<Option<CheckedFunctionRef<'static>>, Diagnostic>>()
        + size_of::<Result<Option<usize>, Diagnostic>>()
        + size_of::<[usize; 8]>()
        + LinkedSymbols::query_work_metadata_bytes()
}

pub(in crate::elaboration::checked_rows) fn find(
    checker: &Checker<'_>,
    functions: &[usize],
    key: &SymbolKey,
    derivation: &SourceDerivation,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<usize>, Diagnostic> {
    charge(3)?;
    let (mut low, mut high) = (0, functions.len());
    while low < high {
        charge(6)?;
        let middle = low + (high - low) / 2;
        let ordinal = functions[middle];
        let origin = checker.functions[ordinal]
            .as_ref()
            .expect("admitted original body")
            .source_origin
            .as_ref()
            .expect("admitted original provenance");
        let mut order =
            LinkedSymbols::compare_key_with_work(&origin.declaration, key, &mut |count| {
                charge(count)
            })?;
        if order == Ordering::Equal {
            charge(2)?;
            order = origin.derivation.cmp(derivation);
        }
        match order {
            Ordering::Less => low = middle + 1,
            Ordering::Greater => high = middle,
            Ordering::Equal => return Ok(Some(ordinal)),
        }
    }
    Ok(None)
}

impl<'a> CheckedRowIndex<'a, '_> {
    pub(in crate::elaboration::checked_rows) fn function_with_work(
        &self,
        declaration: &SymbolKey,
        derivation: &SourceDerivation,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<CheckedFunctionRef<'a>>, Diagnostic> {
        find(
            &self.summary.checker,
            &self.functions,
            declaration,
            derivation,
            charge,
        )
        .map(|ordinal| ordinal.map(|ordinal| self.handle(ordinal)))
    }

    pub(in crate::elaboration::checked_rows) fn at_ordinal_with_work(
        &self,
        ordinal: usize,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<CheckedFunctionRef<'a>>, Diagnostic> {
        charge(5)?;
        let Some(origin) = self
            .summary
            .checker
            .functions
            .get(ordinal)
            .and_then(Option::as_ref)
            .and_then(|function| function.source_origin.as_ref())
        else {
            return Ok(None);
        };
        self.function_with_work(&origin.declaration, &origin.derivation, charge)
            .map(|member| member.filter(|member| member.ordinal == ordinal))
    }
}
