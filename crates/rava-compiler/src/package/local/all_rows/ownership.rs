//! Original row declarations move once into the shared checked ownership table.
use super::{
    routes::RowRoutes,
    schedule::{RowOriginals, input},
};
use crate::{
    package::{
        diagnostics,
        interface::{
            admission::{Budget, MAXIMUM},
            common::CommonSource,
        },
    },
    source_ownership::{collect_with_budget, retained_bytes},
};
use rava_core::{
    VerificationError,
    source_ownership::{
        AdmittedRowOwnership, CheckedSourceModule, SourceOwnership, SourceOwnershipTable,
    },
};
use rava_source::{Diagnostic, SourceSnapshot, Span, identity::ModuleIdentity};
use std::{mem::size_of, sync::Arc};

pub(crate) struct RowOwnership {
    table: Arc<SourceOwnershipTable>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}

// Local collection and core transfer use these headers beside the final owner.
// The core receipt itself includes its result header and construction workspace.
const WORKSPACE: usize = size_of::<Budget>()
    + size_of::<Vec<SourceOwnership>>()
    + size_of::<SourceOwnership>()
    + size_of::<sha2::Sha256>()
    + size_of::<[u8; 32]>()
    + 16 * size_of::<usize>();
const ARC_CONTROL: usize = 2 * size_of::<usize>();
const RESOURCE: &str = "row source ownership metadata bytes";

type RowWork<'a> = &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>;
enum CoreWorkFailure {
    Verification(VerificationError),
    Work(Diagnostic),
}
impl From<VerificationError> for CoreWorkFailure {
    fn from(error: VerificationError) -> Self {
        Self::Verification(error)
    }
}
// The metered entry/implementation borrows, Core callback capture and mapper
// coexist with the established collection owners. Core's table/result header
// transfers once; these charge only the new error/return layout beyond it.
const METERED_WORKSPACE: usize = WORKSPACE
    + 2 * size_of::<RowWork<'_>>()
    + size_of::<&mut RowWork<'_>>()
    + size_of::<CoreWorkFailure>()
    + size_of::<Result<(), CoreWorkFailure>>()
    + size_of::<Result<AdmittedRowOwnership, CoreWorkFailure>>()
        .saturating_sub(size_of::<AdmittedRowOwnership>())
    + size_of::<Result<RowOwnership, Diagnostic>>().saturating_sub(size_of::<RowOwnership>());

impl RowOwnership {
    #[cfg(test)]
    pub(crate) fn collect(
        routes: &RowRoutes<'_, '_, '_>,
        imported: &[CheckedSourceModule<'_>],
        additional_retained: usize,
    ) -> Result<Self, Diagnostic> {
        Self::with_limit(routes, imported, additional_retained, MAXIMUM)
    }
    #[cfg(test)]
    fn with_limit(
        routes: &RowRoutes<'_, '_, '_>,
        imported: &[CheckedSourceModule<'_>],
        additional_retained: usize,
        maximum: usize,
    ) -> Result<Self, Diagnostic> {
        let plan = routes.plan();
        let fallback = routes.modules().discovery().nodes()[0].manifest_source();
        let at = fallback.span(0..0).expect("captured manifest start");
        let baseline = routes
            .modules()
            .metadata_bytes()
            .saturating_add(routes.metadata_bytes())
            .saturating_add(additional_retained);
        let mut budget = Budget::package(maximum, at, RESOURCE);
        budget.reserve(baseline)?;
        budget.reserve(size_of::<Self>() + WORKSPACE)?;
        originals(plan.originals(), plan.sources(), fallback)?;

        // Capture owns the shared backing; Core owns one shallow snapshot wrapper
        // per local original. Its separate table receipt excludes these wrappers.
        let snapshot_bytes = plan
            .sources()
            .len()
            .saturating_mul(size_of::<SourceSnapshot>() + ARC_CONTROL);
        budget.reserve(snapshot_bytes)?;

        let before_collection = budget.used();
        let mut local = budget.vector(plan.sources().len())?;
        for (original, source) in plan.originals().sources().iter().zip(plan.sources()) {
            local.push(collect_with_budget(
                Arc::new(original.captured().source().clone()),
                source.declarations,
                source.owner,
                None,
                &mut budget,
            )?);
        }
        let actual = retained_bytes(&local)?;
        let reserved = budget.used() - before_collection;
        if actual > reserved {
            budget.reserve(actual - reserved)?;
        } else {
            budget.release(reserved - actual);
        }
        // The core receives this vector's backing and descendants. Everything
        // else stays in the external baseline while its old/new indexes overlap.
        let external = budget.used() - actual;
        let core = SourceOwnershipTable::new_row_with_metadata_limit(
            local,
            Vec::new(),
            plan.originals().row(),
            imported,
            budget.remaining().saturating_add(actual),
        )
        .map_err(|error| core_error(error, external, at))?;
        budget.release(actual);
        budget.reserve(core.peak_metadata_bytes())?;
        budget.release(core.peak_metadata_bytes() - core.metadata_bytes());

        // Arc allocation coexists with the core result's inline table header.
        // After the move only the table's new header and control block remain.
        budget.reserve(ARC_CONTROL + size_of::<SourceOwnershipTable>())?;
        let table = Arc::new(core.into_table());
        budget.release(size_of::<AdmittedRowOwnership>());
        let peak_metadata_bytes = budget.peak() - baseline;
        budget.release(WORKSPACE);
        let metadata_bytes = budget.used() - baseline;
        debug_assert_eq!(
            metadata_bytes,
            size_of::<Self>() + ARC_CONTROL + table.metadata_bytes() + snapshot_bytes
        );
        Ok(Self {
            table,
            metadata_bytes,
            peak_metadata_bytes,
        })
    }
    pub(crate) fn collect_with_work(
        routes: &RowRoutes<'_, '_, '_>,
        imported: &[CheckedSourceModule<'_>],
        additional_retained: usize,
        work: RowWork<'_>,
    ) -> Result<Self, Diagnostic> {
        Self::with_work_limit(routes, imported, additional_retained, MAXIMUM, work)
    }
    fn with_work_limit(
        routes: &RowRoutes<'_, '_, '_>,
        imported: &[CheckedSourceModule<'_>],
        additional_retained: usize,
        maximum: usize,
        work: RowWork<'_>,
    ) -> Result<Self, Diagnostic> {
        let plan = routes.plan();
        let fallback = routes.modules().discovery().nodes()[0].manifest_source();
        let at = fallback.span(0..0).expect("captured manifest start");
        let baseline = routes
            .modules()
            .metadata_bytes()
            .saturating_add(routes.metadata_bytes())
            .saturating_add(additional_retained);
        let mut budget = Budget::package(maximum, at, RESOURCE);
        budget.reserve(baseline)?;
        budget.reserve(size_of::<Self>() + METERED_WORKSPACE)?;
        originals(plan.originals(), plan.sources(), fallback)?;
        let snapshot_bytes = plan
            .sources()
            .len()
            .saturating_mul(size_of::<SourceSnapshot>() + ARC_CONTROL);
        budget.reserve(snapshot_bytes)?;

        let before_collection = budget.used();
        let mut local = budget.vector(plan.sources().len())?;
        for (original, source) in plan.originals().sources().iter().zip(plan.sources()) {
            local.push(collect_with_budget(
                Arc::new(original.captured().source().clone()),
                source.declarations,
                source.owner,
                None,
                &mut budget,
            )?);
        }
        let actual = retained_bytes(&local)?;
        let reserved = budget.used() - before_collection;
        if actual > reserved {
            budget.reserve(actual - reserved)?;
        } else {
            budget.release(reserved - actual);
        }
        let external = budget.used() - actual;
        let core = SourceOwnershipTable::new_row_with_metadata_limit_and_work(
            local,
            Vec::new(),
            plan.originals().row(),
            imported,
            budget.remaining().saturating_add(actual),
            &mut |count| work(count).map_err(CoreWorkFailure::Work),
        )
        .map_err(|error| match error {
            CoreWorkFailure::Verification(error) => core_error(error, external, at),
            CoreWorkFailure::Work(error) => error,
        })?;
        budget.release(actual);
        budget.reserve(core.peak_metadata_bytes())?;
        budget.release(core.peak_metadata_bytes() - core.metadata_bytes());

        budget.reserve(ARC_CONTROL + size_of::<SourceOwnershipTable>())?;
        let table = Arc::new(core.into_table());
        budget.release(size_of::<AdmittedRowOwnership>());
        let peak_metadata_bytes = budget.peak() - baseline;
        budget.release(METERED_WORKSPACE);
        let metadata_bytes = budget.used() - baseline;
        debug_assert_eq!(
            metadata_bytes,
            size_of::<Self>() + ARC_CONTROL + table.metadata_bytes() + snapshot_bytes
        );
        Ok(Self {
            table,
            metadata_bytes,
            peak_metadata_bytes,
        })
    }
    pub(crate) fn table(&self) -> &Arc<SourceOwnershipTable> {
        &self.table
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
    pub(crate) fn into_table(self) -> Arc<SourceOwnershipTable> {
        self.table
    }
}

fn originals(
    originals: &RowOriginals<'_>,
    sources: &[CommonSource<'_>],
    fallback: &SourceSnapshot,
) -> Result<(), Diagnostic> {
    let row = originals.row();
    if row.sources().count() != originals.sources().len()
        || sources.len() != originals.sources().len()
    {
        return Err(input(
            fallback,
            "The ownership row needs every selected original source exactly once.",
        ));
    }
    for ((content, original), source) in row.sources().zip(originals.sources()).zip(sources) {
        let captured = original.captured();
        let snapshot = captured.source();
        if !std::ptr::eq(content, original.content())
            || content.path() != captured.path().as_str()
            || content.length() != captured.length()
            || content.digest() != captured.digest()
            || !std::ptr::eq(source.source, snapshot)
            || source.source.file() != snapshot.file()
            || source.source.revision() != snapshot.revision()
            || !std::ptr::eq(source.source.text(), snapshot.text())
            || !matches!(source.owner, ModuleIdentity::Local { instance, domain }
                if instance == row.instance().as_str() && domain == &content.module().domain)
            || source.declarations.domain.as_deref() != Some(content.module().domain.as_str())
        {
            return Err(input(
                snapshot,
                "The ownership row must retain the selected path, original snapshot and module identity.",
            ));
        }
    }
    Ok(())
}

fn core_error(error: VerificationError, external: usize, fallback: Span) -> Diagnostic {
    if let Some((resource, maximum, observed)) = &error.1.budget {
        let at = Some(error.1.span.unwrap_or(fallback));
        if resource == "source ownership metadata bytes" {
            return diagnostics::limit(
                RESOURCE,
                external.saturating_add(*maximum) as u64,
                external.saturating_add(*observed) as u64,
                at,
            );
        }
        return diagnostics::limit(resource, *maximum as u64, *observed as u64, at);
    }
    error.at(fallback).diagnostic()
}

#[cfg(test)]
mod tests;
