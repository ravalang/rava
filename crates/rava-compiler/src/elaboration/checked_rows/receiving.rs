//! Complete local checking beside already settled child implementation families.
use super::*;
use headers::PreparedImports;
use store::CheckedRowStore;

/// The baseline retains sources, plans, routes and the complete checked store.
/// This operation consumes the linked row and preparation; their new storage
/// is measured here beside that baseline and transferred to the returned row.
pub(crate) fn check_row_with_imports<'originals>(
    mut module: ast::Module,
    calls: Calls,
    authorities: RowAuthorities<'originals>,
    mut imports: PreparedImports<'_, 'originals>,
    retained_metadata: usize,
) -> Result<CheckedRowSummary<'originals>, Vec<Diagnostic>> {
    let first = authorities.originals.first().ok_or_else(|| {
        use rava_source::diagnostic::{Explanation, FactValue, Reason};
        let mut explanation = Explanation::new(Reason::MetadataReference);
        explanation.fact(
            FactValue::Source {
                name: "receiving row".into(),
                byte_offset: None,
                byte_length: None,
            },
            None,
        );
        explanation.fact(
            FactValue::Requirement {
                rule: "R065".into(),
                detail: "A receiving row needs its admitted original source owners.".into(),
            },
            None,
        );
        vec![
            Diagnostic::error(
                "E_METADATA",
                "A receiving row needs its admitted original source owners.",
            )
            .explained(explanation),
        ]
    })?;
    let at = first.source.span(0..0).expect("original source span");
    let store = imports.store();
    let import_bytes = imports.metadata_bytes();
    let baseline = retained_metadata.saturating_add(import_bytes);
    let mut preparation = Budget::package(MAXIMUM, at, "receiving row metadata bytes");
    preparation.reserve(baseline).map_err(one)?;
    imports
        .validate_receiver(&calls, &authorities, &mut preparation)
        .map_err(one)?;
    common::validate_linked(&module, authorities.originals, &mut preparation).map_err(one)?;
    // The complete receiving link remains live while its headers are installed.
    let fragments = |fragment: &rava_source::SourceFragment| authorities.fragment(fragment);
    let mut input = storage::RetainedSize::new(preparation.remaining(), at, &fragments);
    input
        .add(size_of::<ast::Module>() + size_of::<Calls>())
        .map_err(one)?;
    syntax_storage::add_module(&module, &mut input).map_err(one)?;
    calls_storage::add_original_wrappers(&calls, authorities.originals, &mut input).map_err(one)?;
    calls_storage::add_calls(&calls, &mut input, &|value| {
        authorities.presentation(&calls, value, at)
    })
    .map_err(one)?;
    let input_bytes = input.bytes();
    preparation.reserve(input.peak_bytes()).map_err(one)?;
    preparation.release(input.peak_bytes() - input_bytes);
    drop(input);
    let initialized = constants::initializers(&mut module, &calls)?;
    drop(calls);
    let mut checker = Checker::empty(&module, false, None, &initialized);
    checker.assistance_enabled = false;
    checker.register_local_types(&module).map_err(one)?;
    imports
        .initialize(&mut checker, &module, &initialized, &mut preparation)
        .map_err(one)?;
    drop(initialized);
    let preparation_peak = preparation.peak();
    drop(preparation);
    checker.check_source_bodies().map_err(one)?;
    if !checker.holes.is_empty() {
        return Err(checker.hole_diagnostics(0));
    }
    if !checker.diagnostics.is_empty() {
        return Err(std::mem::take(&mut checker.diagnostics));
    }
    ownership::check_all(&mut checker).map_err(one)?;
    discard_working_state(&mut checker);

    // All safety scratch is admitted beside the actual checked row capacity.
    let mut budget = measured(&checker, &module, &authorities, store, baseline, at).map_err(one)?;
    let mut peak = preparation_peak.max(budget.peak());
    let affine_peak =
        ownership::check_imported_instances(&checker, store, budget.used(), at).map_err(one)?;
    peak = peak.max(budget.used().saturating_add(affine_peak));
    let task_peak =
        task_ownership::check_imported(&checker, store, budget.used(), at).map_err(one)?;
    peak = peak.max(budget.used().saturating_add(task_peak));
    let rule_peak = checker
        .fingerprint_rules_imported(store, budget.used())
        .map_err(one)?;
    peak = peak.max(budget.used().saturating_add(rule_peak));
    // Rule fingerprints and dependencies have now joined the retained state.
    budget = measured(&checker, &module, &authorities, store, baseline, at).map_err(one)?;
    peak = peak.max(budget.peak());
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
    peak = peak.max(budget.peak());
    // Its borrowed indexes are no longer needed after the completed projection.
    drop(imports);
    // Attached presentation mirrors reservations made after attachment only.
    // The preparation belongs to the pre-attachment baseline, so final receipt
    // subtraction happens directly instead of releasing it through that mirror.
    let metadata_bytes = budget.used() - retained_metadata - import_bytes;
    let checker = checker.detach_module().attach_module(Box::new(module));
    Ok(CheckedRowSummary {
        checker,
        common,
        _authorities: authorities,
        metadata_bytes,
        peak_metadata_bytes: peak - retained_metadata,
    })
}

fn one(error: Diagnostic) -> Vec<Diagnostic> {
    vec![error]
}

fn measured(
    checker: &Checker<'_>,
    module: &ast::Module,
    authorities: &RowAuthorities<'_>,
    store: &CheckedRowStore<'_>,
    baseline: usize,
    at: Span,
) -> Result<Budget, Diagnostic> {
    let mut budget = Budget::package(MAXIMUM, at, "receiving row metadata bytes");
    budget.reserve(baseline)?;
    let fragments = |fragment: &rava_source::SourceFragment| authorities.fragment(fragment);
    let mut size = storage::RetainedSize::new(budget.remaining(), at, &fragments);
    size.add(
        size_of::<CheckedRowSummary>() - size_of::<CommonContracts>() + size_of::<ast::Module>(),
    )?;
    checker
        .imported_functions
        .credit_external_origins(checker, store, &mut size)?;
    syntax_storage::add_module(module, &mut size)?;
    calls_storage::add_original_wrappers(
        &checker.standard_intrinsics,
        authorities.originals,
        &mut size,
    )?;
    typed_storage::add_checker(checker, &mut size, &|value| {
        authorities.presentation(&checker.standard_intrinsics, value, at)
    })?;
    let (retained, peak) = (size.bytes(), size.peak_bytes());
    drop(size);
    budget.reserve(peak)?;
    budget.release(peak - retained);
    Ok(budget)
}

#[cfg(test)]
mod tests;
