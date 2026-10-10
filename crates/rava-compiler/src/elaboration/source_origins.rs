//! Original callable declarations retained through source checking and lowering.
use super::*;
use rava_core::source_ownership::{SnapshotRef, SourceDerivation};
use rava_source::identity::{SymbolKey, SymbolKind};

#[derive(Clone, Debug)]
pub(crate) struct CheckedOrigin {
    pub declaration: SymbolKey,
    pub source: SnapshotRef,
    pub declaration_span: Span,
    pub derivation: SourceDerivation,
    /// Generic order belongs to the original declaration, including for lambdas.
    pub rigids: Vec<usize>,
}

#[derive(Clone, Debug)]
pub(crate) enum NormalizedOrigin {
    Source {
        origin: CheckedOrigin,
        arguments: Vec<ast::Type>,
    },
    Generated(LoweringRecipe),
}

#[derive(Clone, Debug)]
pub(crate) struct LoweringRecipe {
    pub kind: LoweringKind,
    pub types: Vec<ast::Type>,
    pub targets: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) enum LoweringKind {
    Prelude {
        operation: String,
    },
    ClosureConstruct {
        case: usize,
    },
    ClosureDispatch,
    RuleCheck {
        rule: SymbolKey,
        fingerprint: String,
        label: String,
        case: usize,
        must: bool,
    },
}

fn missing(span: Span) -> Diagnostic {
    rava_core::VerificationError::new(
        rava_core::verification::Check::SourceFunctionDeclarationMissing,
    )
    .at(span)
    .diagnostic()
}

impl Checker<'_> {
    pub(super) fn callable_origin(
        &self,
        name: &str,
        kind: SymbolKind,
        rigids: &[usize],
        span: Span,
    ) -> Result<Option<CheckedOrigin>, Diagnostic> {
        let Some(table) = self.standard_intrinsics.source_ownership()? else {
            return Ok(None);
        };
        let (declaration, derivation) = if kind == SymbolKind::Function
            && let Some(origin) = self.standard_intrinsics.initializer_origins.get(name)
        {
            (origin, SourceDerivation::SourceLowering { ordinal: 0 })
        } else if kind == SymbolKind::Function
            && let Some(origin) = self.standard_intrinsics.entry_origins.get(name)
        {
            (origin, SourceDerivation::SourceLowering { ordinal: 0 })
        } else {
            (
                self.standard_intrinsics
                    .symbols
                    .get(&(kind, name.into()))
                    .ok_or_else(|| missing(span))?,
                SourceDerivation::Body,
            )
        };
        let checked = table
            .declaration(&declaration.key)
            .ok_or_else(|| missing(span))?;
        let exact = checked.kind() == kind && checked.declaration_span() == span;
        let initializer = matches!(derivation, SourceDerivation::SourceLowering { ordinal: 0 })
            && checked.kind() == SymbolKind::Constant
            && checked.declaration_span().file() == span.file()
            && checked.declaration_span().revision() == span.revision()
            && checked.declaration_span().range().start <= span.range().start
            && checked.declaration_span().range().end >= span.range().end;
        if !exact && !initializer {
            return Err(missing(span));
        }
        Ok(Some(CheckedOrigin {
            declaration: checked.key().clone(),
            source: checked.snapshot_ref(),
            declaration_span: checked.declaration_span(),
            derivation,
            rigids: rigids.to_vec(),
        }))
    }

    pub(super) fn derived_origin(
        &mut self,
        parent: &Option<CheckedOrigin>,
        lambda: bool,
        span: Span,
    ) -> Result<Option<CheckedOrigin>, Diagnostic> {
        let Some(mut origin) = parent.clone() else {
            return Ok(None);
        };
        // Ordinal zero is reserved for the constant initializer or entry wrapper.
        let ordinal = self
            .source_ordinals
            .entry(origin.declaration.clone())
            .or_insert(1);
        if *ordinal >= rava_core::MAX_FUNCTIONS {
            return Err(type_diagnostics::limit(
                "source function derivation ordinals",
                rava_core::MAX_FUNCTIONS,
                ordinal.saturating_add(1),
                "R068",
                span,
            ));
        }
        origin.derivation = if lambda {
            SourceDerivation::Lambda { ordinal: *ordinal }
        } else {
            SourceDerivation::SourceLowering { ordinal: *ordinal }
        };
        *ordinal += 1;
        Ok(Some(origin))
    }
}

#[cfg(test)]
#[path = "source_origins_tests.rs"]
mod tests;
