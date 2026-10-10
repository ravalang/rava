//! Exact source-row authority and canonical handles for retained checked bodies.
use super::*;
use crate::package::local::all_rows::schedule::{RowOriginal, RowOriginals};
use crate::package::local::all_rows::standard::StandardPlan;
use rava_core::source_ownership::SourceDerivation;
use rava_source::{
    SourceSnapshot,
    identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind},
    package_identity::{ContentSourceRow, Digest},
};
use source_origins::CheckedOrigin;
use std::borrow::Cow;
pub(super) mod authority;
#[derive(Clone, Copy)]
enum FunctionAuthority<'a> {
    Local(&'a ContentSourceRow<'a>),
    Standard(&'a StandardPlan<'a, 'a>),
}
impl PartialEq for FunctionAuthority<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Local(a), Self::Local(b)) => std::ptr::eq(*a, *b),
            (Self::Standard(a), Self::Standard(b)) => std::ptr::eq(*a, *b),
            _ => false,
        }
    }
}
impl Eq for FunctionAuthority<'_> {}

pub(crate) struct CheckedRowIndex<'a, 'originals> {
    summary: &'a CheckedRowSummary<'originals>,
    originals: &'a RowOriginals<'originals>,
    functions: Cow<'a, [usize]>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
#[derive(Clone, Copy)]
pub(in crate::elaboration) struct CheckedFunctionRef<'a> {
    checker: &'a Checker<'static>,
    authority: FunctionAuthority<'a>,
    ordinal: usize,
}
impl PartialEq for CheckedFunctionRef<'_> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.checker, other.checker)
            && self.authority == other.authority
            && self.ordinal == other.ordinal
    }
}
impl Eq for CheckedFunctionRef<'_> {}

pub(in crate::elaboration) struct AdmittedRowType {
    value: InlineType,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
fn invalid(detail: &str, span: Span) -> Diagnostic {
    interface_concepts::reference_failure("checked source row", detail, span)
}
fn owned(owner: &ModuleIdentity, instance: &Digest) -> bool {
    matches!(owner, ModuleIdentity::Local { instance: actual, .. } if actual == instance.as_str())
}
fn matches_module(owner: &ModuleIdentity, original: &RowOriginal<'_>) -> bool {
    let rava_source::package_identity::ModuleOwner::Local { instance: expected } =
        &original.content().module().owner
    else {
        return false;
    };
    matches!(owner, ModuleIdentity::Local { instance, domain }
        if instance == expected.as_str() && domain == &original.content().module().domain)
}
fn same_source(actual: &SourceSnapshot, expected: &SourceSnapshot) -> bool {
    actual.file() == expected.file()
        && actual.name() == expected.name()
        && actual.revision() == expected.revision()
        && std::ptr::eq(actual.text(), expected.text())
}
impl<'a, 'originals> CheckedRowIndex<'a, 'originals> {
    pub(crate) fn new(
        summary: &'a CheckedRowSummary<'originals>,
        originals: &'a RowOriginals<'originals>,
        retained_metadata: usize,
    ) -> Result<Self, Diagnostic> {
        let first = originals
            .sources()
            .first()
            .map(|row| row.captured().source())
            .or_else(|| summary._authorities.originals.first().map(|row| row.source))
            .expect("a checked summary retains an original source");
        let admitted = authority::admit(
            summary,
            authority::OriginalAuthority::Local(originals),
            retained_metadata,
            size_of::<Self>(),
            first.span(0..0).expect("original span"),
        )?;
        Ok(Self {
            summary,
            originals,
            functions: Cow::Owned(admitted.functions),
            metadata_bytes: admitted.metadata_bytes,
            peak_metadata_bytes: admitted.peak_metadata_bytes,
        })
    }
    /// Store-only ownership transfer; the constructor has validated every ordinal.
    pub(super) fn into_ordinals(self) -> Vec<usize> {
        match self.functions {
            Cow::Owned(values) => values,
            Cow::Borrowed(_) => unreachable!("only the owned admission index is transferred"),
        }
    }
    pub(super) fn borrowed(
        summary: &'a CheckedRowSummary<'originals>,
        originals: &'a RowOriginals<'originals>,
        functions: &'a [usize],
    ) -> Self {
        Self {
            summary,
            originals,
            functions: Cow::Borrowed(functions),
            metadata_bytes: size_of::<Self>(),
            peak_metadata_bytes: size_of::<Self>(),
        }
    }
    pub(super) fn ordinal(&self, member: CheckedFunctionRef<'_>) -> Option<usize> {
        (std::ptr::eq(member.checker, &self.summary.checker)
            && member.authority == FunctionAuthority::Local(self.originals.row())
            && self.at_ordinal(member.ordinal).is_some())
        .then_some(member.ordinal)
    }
    pub(super) fn at_ordinal(&self, ordinal: usize) -> Option<CheckedFunctionRef<'a>> {
        let origin = self
            .summary
            .checker
            .functions
            .get(ordinal)?
            .as_ref()?
            .source_origin
            .as_ref()?;
        self.function(&origin.declaration, &origin.derivation)
            .filter(|member| member.ordinal == ordinal)
    }
    pub(crate) fn instance(&self) -> &Digest {
        self.originals.row().instance()
    }
    pub(super) fn view(&self) -> CheckedRowView<'_, 'static> {
        self.summary.view()
    }
    pub(crate) fn common(&self) -> &CommonContracts {
        self.summary.common()
    }
    pub(crate) fn module_owners(&self) -> impl Iterator<Item = &ModuleIdentity> {
        self.summary
            ._authorities
            .originals
            .iter()
            .filter(|row| owned(row.owner, self.instance()))
            .map(|row| row.owner)
    }
    pub(in crate::elaboration) fn public_operations(
        &self,
    ) -> impl Iterator<
        Item = (
            &crate::standard_intrinsics::DeclarationOrigin,
            SourceDerivation,
        ),
    > {
        let calls = &self.summary.checker.standard_intrinsics;
        calls
            .symbols
            .values()
            .filter(|origin| {
                origin.public
                    && owned(&origin.key.module, self.instance())
                    && matches!(origin.key.kind, SymbolKind::Function | SymbolKind::Rule)
            })
            .map(|origin| (origin, SourceDerivation::Body))
            .chain(
                calls
                    .initializer_origins
                    .values()
                    .filter(|origin| {
                        origin.public
                            && owned(&origin.key.module, self.instance())
                            && origin.key.kind == SymbolKind::Constant
                    })
                    .map(|origin| (origin, SourceDerivation::SourceLowering { ordinal: 0 })),
            )
    }
    pub(crate) fn row_name(&self) -> Option<&str> {
        self.originals.row().name()
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn functions(&self) -> impl Iterator<Item = CheckedFunctionRef<'a>> {
        self.functions.iter().map(|&ordinal| self.handle(ordinal))
    }
    pub(in crate::elaboration) fn function(
        &self,
        declaration: &SymbolKey,
        derivation: &SourceDerivation,
    ) -> Option<CheckedFunctionRef<'a>> {
        self.functions
            .binary_search_by(|&ordinal| {
                let origin = self.handle(ordinal).origin();
                (&origin.declaration, &origin.derivation).cmp(&(declaration, derivation))
            })
            .ok()
            .map(|index| self.handle(self.functions[index]))
    }
    fn handle(&self, ordinal: usize) -> CheckedFunctionRef<'a> {
        CheckedFunctionRef {
            checker: &self.summary.checker,
            authority: FunctionAuthority::Local(self.originals.row()),
            ordinal,
        }
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}
impl<'a> CheckedFunctionRef<'a> {
    pub(super) fn standard(
        checker: &'a Checker<'static>,
        plan: &'a StandardPlan<'a, 'a>,
        ordinal: usize,
    ) -> Self {
        Self {
            checker,
            authority: FunctionAuthority::Standard(plan),
            ordinal,
        }
    }

    pub(in crate::elaboration) fn origin(&self) -> &'a CheckedOrigin {
        self.function()
            .source_origin
            .as_ref()
            .expect("admitted row origin")
    }
    pub(in crate::elaboration) fn function(&self) -> &'a Function {
        self.checker.functions[self.ordinal]
            .as_ref()
            .expect("admitted checked body")
    }
    pub(in crate::elaboration) fn borrowed_parameters(
        &self,
    ) -> Result<&'a BTreeSet<String>, Diagnostic> {
        self.checker
            .borrowed_parameters
            .get(&self.function().name)
            .ok_or_else(|| {
                invalid(
                    "The checked implementation needs its completed ownership summary.",
                    self.origin().declaration_span,
                )
            })
    }
    pub(in crate::elaboration) fn view(&self) -> CheckedRowView<'a, 'static> {
        CheckedRowView::new(self.checker)
    }
    pub(in crate::elaboration) fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub(in crate::elaboration) fn canonical_type(
        &self,
        ty: &Ty,
        span: Span,
        retained_metadata: usize,
    ) -> Result<AdmittedRowType, Diagnostic> {
        let mut budget = Budget::package(MAXIMUM, span, "checked-row type metadata bytes");
        budget.reserve(retained_metadata)?;
        budget.reserve(size_of::<AdmittedRowType>())?;
        let origin = self.origin();
        let value = export::concept_result_admitted(
            self.checker,
            ty,
            &origin.declaration,
            &origin.rigids,
            span,
            &mut budget,
        )?;
        Ok(AdmittedRowType {
            value,
            metadata_bytes: budget.used() - retained_metadata,
            peak_metadata_bytes: budget.peak() - retained_metadata,
        })
    }
}
impl AdmittedRowType {
    pub(in crate::elaboration) fn value(&self) -> &InlineType {
        &self.value
    }
    pub(in crate::elaboration) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(in crate::elaboration) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}
#[cfg(test)]
mod tests;

pub(super) mod query;
mod work;
