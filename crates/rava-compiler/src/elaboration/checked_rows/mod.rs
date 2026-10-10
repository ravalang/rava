//! Compiler-owned checked rows and shared read-only semantic access.
use super::*;
use crate::{
    package::{
        interface::{
            admission::{Budget, MAXIMUM},
            common::{self, CommonContracts, CommonSource},
        },
        local::{CheckedImport, CheckedSourceGraph},
    },
    standard_intrinsics::Calls,
};
use std::{mem::size_of, sync::Arc};
mod calls_storage;
pub(crate) mod families;
pub(crate) mod headers;
pub(super) mod imports;
pub(crate) mod index;
mod module;
mod receiving;
pub(crate) use receiving::check_row_with_imports;
mod semantic_storage;
pub(crate) mod standard;
mod storage;
pub(crate) mod store;
pub(crate) mod syntax_receipt;
mod syntax_storage;
mod typed_storage;
pub(super) use module::ModuleStorage;

/// Referenced source/graph/route allocations belong to the caller's baseline.
/// The retained row borrows their owners through its complete lifetime.
pub(crate) struct RowAuthorities<'a> {
    pub originals: &'a [CommonSource<'a>],
    pub graph: Option<&'a Arc<CheckedSourceGraph>>,
    pub example_imports: Option<&'a Arc<Vec<CheckedImport>>>,
}
impl RowAuthorities<'_> {
    fn fragment(&self, fragment: &rava_source::SourceFragment) -> bool {
        self.originals.iter().any(|row| {
            row.source
                .slice(fragment.span())
                .is_ok_and(|text| std::ptr::eq(text, fragment.text()))
        })
    }
    fn presentation(
        &self,
        calls: &Calls,
        presentation: &presentation::NamePresentation,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let dependencies = presentation.retained_dependencies();
        let graph = match (dependencies.graph, self.graph) {
            (None, _) => true,
            (Some(actual), Some(expected)) => Arc::ptr_eq(actual, expected),
            _ => false,
        };
        let imports = match (dependencies.example_imports, self.example_imports) {
            (None, _) => true,
            (Some(actual), Some(expected)) => Arc::ptr_eq(actual, expected),
            _ => false,
        };
        let symbols = calls
            .linked_symbols
            .as_ref()
            .is_some_and(|expected| Arc::ptr_eq(dependencies.symbols, expected));
        let owners = calls
            .source_ownership
            .as_ref()
            .and_then(|o| o.as_ref().ok())
            .is_some_and(|expected| Arc::ptr_eq(dependencies.owners, expected));
        if graph && imports && symbols && owners {
            Ok(())
        } else {
            Err(interface_concepts::reference_failure(
                "checked row presentation",
                "The retained presentation must share its admitted graph, routes, symbols and original owners.",
                span,
            ))
        }
    }
}

pub(crate) struct CheckedRowSummary<'a> {
    checker: Checker<'static>,
    common: CommonContracts,
    _authorities: RowAuthorities<'a>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
impl CheckedRowSummary<'_> {
    pub(crate) fn common(&self) -> &CommonContracts {
        &self.common
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
    pub(super) fn view(&self) -> CheckedRowView<'_, 'static> {
        CheckedRowView::new(&self.checker)
    }
}

/// First freeze primitive: preserve the complete existing checking pipeline.
/// The later row scheduler supplies checked imported headers before this freeze.
pub(crate) fn check_complete_row<'a>(
    mut module: ast::Module,
    calls: Calls,
    authorities: RowAuthorities<'a>,
    retained_metadata: usize,
) -> Result<CheckedRowSummary<'a>, Vec<Diagnostic>> {
    let Some(first) = authorities.originals.first() else {
        use rava_source::diagnostic::{Explanation, FactValue, Reason};
        let mut explanation = Explanation::new(Reason::MetadataReference);
        explanation.fact(
            FactValue::Source {
                name: "checked row".into(),
                byte_offset: None,
                byte_length: None,
            },
            None,
        );
        explanation.fact(
            FactValue::Requirement {
                rule: "R065".into(),
                detail: "A checked row needs its admitted original source owners.".into(),
            },
            None,
        );
        return Err(vec![
            Diagnostic::error(
                "E_METADATA",
                "A checked row needs its admitted original source owners.",
            )
            .explained(explanation),
        ]);
    };
    let at = first.source.span(0..0).expect("original source span");
    let mut budget = Budget::package(MAXIMUM, at, "checked-row metadata bytes");
    budget.reserve(retained_metadata).map_err(|e| vec![e])?;
    common::validate_sources(&calls, authorities.originals, &mut budget).map_err(|e| vec![e])?;
    common::validate_linked(&module, authorities.originals, &mut budget).map_err(|e| vec![e])?;
    let initialized = constants::initializers(&mut module, &calls)?;
    drop(calls);
    let mut checker =
        Checker::with_standard(&module, false, None, &initialized).map_err(|e| vec![e])?;
    drop(initialized);
    checker.assistance_enabled = false;
    checker.check_all().map_err(|e| vec![e])?;
    if !checker.holes.is_empty() {
        return Err(checker.hole_diagnostics(0));
    }
    discard_working_state(&mut checker);
    let fragments = |fragment: &rava_source::SourceFragment| authorities.fragment(fragment);
    let presentation = |value: &presentation::NamePresentation| {
        authorities.presentation(&checker.standard_intrinsics, value, at)
    };
    let mut size = storage::RetainedSize::new(budget.remaining(), at, &fragments);
    size.add(
        size_of::<CheckedRowSummary>() - size_of::<CommonContracts>() + size_of::<ast::Module>(),
    )
    .map_err(|e| vec![e])?;
    syntax_storage::add_module(&module, &mut size).map_err(|e| vec![e])?;
    calls_storage::add_original_wrappers(
        &checker.standard_intrinsics,
        authorities.originals,
        &mut size,
    )
    .map_err(|e| vec![e])?;
    typed_storage::add_checker(&checker, &mut size, &presentation).map_err(|e| vec![e])?;
    let (retained, peak) = (size.bytes(), size.peak_bytes());
    drop(size);
    budget.reserve(peak).map_err(|e| vec![e])?;
    budget.release(peak - retained);
    if let Some(presentation) = &checker.standard_intrinsics.presentation {
        budget.attach_presentation(presentation);
    }
    let before_common = budget.used();
    let mut common = interface_concepts::project_common(
        &checker,
        &module,
        &checker.standard_intrinsics,
        authorities.originals,
        &mut budget,
    )?;
    common.set_receipt(
        budget.used() - before_common,
        budget.peak().saturating_sub(before_common),
    );
    let checker = checker.detach_module().attach_module(Box::new(module));
    Ok(CheckedRowSummary {
        checker,
        common,
        _authorities: authorities,
        metadata_bytes: budget.used() - retained_metadata,
        peak_metadata_bytes: budget.peak() - retained_metadata,
    })
}
fn discard_working_state(checker: &mut Checker<'_>) {
    checker.diagnostics = Vec::new();
    checker.holes = Vec::new();
    checker.checking_constants = Vec::new();
    checker.narrative_type_requests = Default::default();
    checker.query_origins = Vec::new();
    checker.argument_origins = Vec::new();
    checker.editor_bindings = None;
    checker.editor_calls = None;
    checker.invalid_types = BTreeMap::new();
    checker.invalid_vocabulary = BTreeMap::new();
    checker.failed_globals = BTreeMap::new();
    checker.requirements = Vec::new();
    checker.solver.discard_inference_history();
}

/// Live and retained rows expose the same solver, layouts and checked bodies.
#[derive(Clone, Copy)]
pub(super) struct CheckedRowView<'a, 'm> {
    checker: &'a Checker<'m>,
}
impl<'a, 'm> CheckedRowView<'a, 'm> {
    pub(super) fn new(checker: &'a Checker<'m>) -> Self {
        Self { checker }
    }
    pub(super) fn checker(self) -> &'a Checker<'m> {
        self.checker
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(in crate::elaboration) mod test_support;
