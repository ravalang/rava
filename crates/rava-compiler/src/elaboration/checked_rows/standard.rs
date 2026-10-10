//! Stable retained owner for the exact captured and completely checked Standard union.
use super::{
    headers::StandardHeaderInventory,
    index::{
        CheckedFunctionRef,
        authority::{self, AdmittedFunctions, OriginalAuthority},
    },
    store::{
        CheckedRowStore, FamilyOwner, FunctionOwner, StoredFamily, StoredFamilyId, StoredFunction,
        StoredStandardId, invalid,
    },
    *,
};
use crate::package::local::{
    all_rows::standard::StandardPlan, configured_modules::ConfiguredModuleSet,
};
use rava_core::source_ownership::SourceDerivation;
use rava_source::identity::SymbolKey;

pub(super) struct StoredStandard<'originals> {
    pub(super) summary: CheckedRowSummary<'originals>,
    plan: &'originals StandardPlan<'originals, 'originals>,
    functions: Vec<usize>,
    pub(super) families: Vec<StoredFamily>,
}
impl StoredStandard<'_> {
    pub(super) fn function_with_work(
        &self,
        ordinal: usize,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<CheckedFunctionRef<'_>>, Diagnostic> {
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
        let found = super::index::query::find(
            &self.summary.checker,
            &self.functions,
            &origin.declaration,
            &origin.derivation,
            charge,
        )?;
        Ok(found
            .filter(|&found| found == ordinal)
            .map(|ordinal| CheckedFunctionRef::standard(&self.summary.checker, self.plan, ordinal)))
    }

    #[cfg(test)]
    pub(super) fn function_index_len(&self) -> usize {
        self.functions.len()
    }
    pub(super) fn function(&self, ordinal: usize) -> Option<CheckedFunctionRef<'_>> {
        let function = self.summary.checker.functions.get(ordinal)?.as_ref()?;
        let origin = function.source_origin.as_ref()?;
        self.functions
            .binary_search_by(|&candidate| {
                let other = self.summary.checker.functions[candidate]
                    .as_ref()
                    .expect("admitted Standard body")
                    .source_origin
                    .as_ref()
                    .expect("admitted Standard origin");
                (&other.declaration, other.derivation)
                    .cmp(&(&origin.declaration, origin.derivation))
            })
            .ok()
            .filter(|&index| self.functions[index] == ordinal)?;
        Some(CheckedFunctionRef::standard(
            &self.summary.checker,
            self.plan,
            ordinal,
        ))
    }
}
impl<'originals> CheckedRowStore<'originals> {
    /// The caller baseline excludes this store and the transferred checked summary.
    pub(crate) fn append_standard(
        &mut self,
        summary: CheckedRowSummary<'originals>,
        plan: &'originals StandardPlan<'originals, 'originals>,
        external_metadata: usize,
    ) -> Result<StoredStandardId, Diagnostic> {
        let at = plan
            .sources()
            .first()
            .map(|source| source.source)
            .unwrap_or_else(|| plan.modules().discovery().nodes()[0].manifest_source())
            .span(0..0)
            .expect("original span");
        let mut budget = self.budget(external_metadata, at)?;
        if self.standard.is_some() {
            return Err(invalid(
                "The complete captured Standard union is retained once.",
                at,
            ));
        }
        budget.reserve(summary.peak_metadata_bytes())?;
        budget.release(summary.peak_metadata_bytes() - summary.metadata_bytes());
        budget.reserve(size_of::<StoredStandardId>())?;
        let index = authority::admit(
            &summary,
            OriginalAuthority::Standard(plan),
            budget.used(),
            size_of::<AdmittedFunctions>(),
            at,
        )?;
        budget.reserve(index.peak_metadata_bytes)?;
        budget.release(index.peak_metadata_bytes - index.metadata_bytes);
        let workspace = size_of::<StoredFamily>()
            + size_of::<Vec<StoredFamily>>()
            + size_of::<Vec<StoredFunction>>()
            + size_of::<StoredFunction>()
            + size_of::<Box<StoredStandard>>();
        budget.reserve(workspace)?;
        budget.reserve(size_of::<StoredStandard>() - size_of::<CheckedRowSummary>())?;
        let original = |ordinal: usize| {
            let origin = summary.checker.functions[ordinal]
                .as_ref()
                .expect("admitted Standard body")
                .source_origin
                .as_ref()
                .expect("admitted Standard origin");
            matches!(
                origin.derivation,
                SourceDerivation::Body | SourceDerivation::SourceLowering { ordinal: 0 }
            )
        };
        let mut families = budget.vector(
            index
                .functions
                .iter()
                .filter(|&&ordinal| original(ordinal))
                .count(),
        )?;
        for &ordinal in index.functions.iter().filter(|&&ordinal| original(ordinal)) {
            let mut members = budget.vector(1)?;
            members.push(StoredFunction {
                owner: FunctionOwner::Standard(StoredStandardId {
                    token: self.token.clone(),
                }),
                ordinal,
            });
            families.push(StoredFamily { members });
        }
        let functions = index.functions;
        budget.release(size_of::<AdmittedFunctions>());
        let standard = Box::new(StoredStandard {
            summary,
            plan,
            functions,
            families,
        });
        let id = StoredStandardId {
            token: self.token.clone(),
        };
        // Validation and every simultaneous allocation have succeeded.
        self.standard = Some(standard);
        budget.release(workspace + size_of::<Budget>());
        self.metadata_bytes = budget.used() - external_metadata - id.metadata_bytes();
        self.peak_metadata_bytes = budget.peak() - external_metadata;
        Ok(id)
    }
    pub(super) fn retained_standard(
        &self,
        id: &StoredStandardId,
        at: Span,
    ) -> Result<&StoredStandard<'originals>, Diagnostic> {
        if !Arc::ptr_eq(&self.token, &id.token) {
            return Err(invalid(
                "The Standard handle belongs to another checked store.",
                at,
            ));
        }
        self.standard
            .as_deref()
            .ok_or_else(|| invalid("The Standard handle needs its retained checked owner.", at))
    }
    pub(crate) fn standard_matches(
        &self,
        id: &StoredStandardId,
        modules: &ConfiguredModuleSet,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        Ok(std::ptr::eq(
            self.retained_standard(id, at)?.plan.modules(),
            modules,
        ))
    }
    pub(crate) fn standard_headers<'a>(
        &'a self,
        id: &StoredStandardId,
        at: Span,
        external_metadata: usize,
    ) -> Result<StandardHeaderInventory<'a>, Diagnostic> {
        let standard = self.retained_standard(id, at)?;
        StandardHeaderInventory::new(
            &standard.summary,
            standard.plan,
            external_metadata.saturating_add(self.metadata_bytes()),
            at,
        )
    }
    pub(crate) fn standard_common(
        &self,
        id: &StoredStandardId,
        at: Span,
    ) -> Result<&CommonContracts, Diagnostic> {
        Ok(self.retained_standard(id, at)?.summary.common())
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn standard_family(
        &self,
        id: &StoredStandardId,
        key: &SymbolKey,
        at: Span,
        external_metadata: usize,
    ) -> Result<Option<StoredFamilyId>, Diagnostic> {
        let mut budget = self.budget(external_metadata, at)?;
        let standard = self.retained_standard(id, at)?;
        let Ok(ordinal) = standard
            .families
            .binary_search_by(|family| self.family_key(family).cmp(key))
        else {
            return Ok(None);
        };
        budget.reserve(size_of::<StoredFamilyId>())?;
        Ok(Some(StoredFamilyId {
            owner: FamilyOwner::Standard(id.clone()),
            ordinal,
        }))
    }
    pub(in crate::elaboration::checked_rows) fn standard_family_with_work(
        &self,
        id: &StoredStandardId,
        key: &SymbolKey,
        at: Span,
        external_metadata: usize,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<StoredFamilyId>, Diagnostic> {
        charge(5)?;
        let mut budget = self.budget(external_metadata, at)?;
        budget.reserve(Self::family_query_workspace_bytes())?;
        let standard = self.retained_standard(id, at)?;
        let Some(ordinal) = super::store::query::find(self, &standard.families, key, charge)?
        else {
            return Ok(None);
        };
        budget.reserve(size_of::<StoredFamilyId>())?;
        Ok(Some(StoredFamilyId {
            owner: FamilyOwner::Standard(id.clone()),
            ordinal,
        }))
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn standard_function(
        &self,
        id: &StoredStandardId,
        key: &SymbolKey,
        derivation: SourceDerivation,
        at: Span,
        external_metadata: usize,
    ) -> Result<Option<StoredFunction>, Diagnostic> {
        let mut budget = self.budget(external_metadata, at)?;
        let standard = self.retained_standard(id, at)?;
        let Ok(index) = standard.functions.binary_search_by(|&ordinal| {
            let origin = standard.summary.checker.functions[ordinal]
                .as_ref()
                .expect("admitted Standard body")
                .source_origin
                .as_ref()
                .expect("admitted Standard origin");
            (&origin.declaration, origin.derivation).cmp(&(key, derivation))
        }) else {
            return Ok(None);
        };
        budget.reserve(size_of::<StoredFunction>())?;
        Ok(Some(StoredFunction {
            owner: FunctionOwner::Standard(id.clone()),
            ordinal: standard.functions[index],
        }))
    }
}

/// Check and transfer once. An empty union supplies no Standard store handle.
pub(crate) fn check_and_store<'originals>(
    store: &mut CheckedRowStore<'originals>,
    plan: &'originals StandardPlan<'originals, 'originals>,
    additional_retained: usize,
) -> Result<Option<StoredStandardId>, Vec<Diagnostic>> {
    let at = plan.modules().discovery().nodes()[0]
        .manifest_source()
        .span(0..0)
        .expect("manifest start");
    plan.validate(at).map_err(|error| vec![error])?;
    if plan.is_empty() {
        return Ok(None);
    }
    if store.standard.is_some() {
        return Err(vec![invalid(
            "The complete captured Standard union is retained once.",
            at,
        )]);
    }
    let baseline = plan
        .modules()
        .metadata_bytes()
        .saturating_add(plan.parsed_metadata_bytes())
        .saturating_add(plan.metadata_bytes())
        .saturating_add(additional_retained);
    let (module, calls) = crate::package::resolve::standard::link(
        plan,
        baseline.saturating_add(store.metadata_bytes()),
    )
    .map_err(|error| vec![error])?;
    #[cfg(test)]
    CHECK_COUNT.with(|count| count.set(count.get() + 1));
    let summary = check_complete_row(
        module,
        calls,
        RowAuthorities {
            originals: plan.sources(),
            graph: None,
            example_imports: None,
        },
        baseline.saturating_add(store.metadata_bytes()),
    )?;
    store
        .append_standard(summary, plan, baseline)
        .map(Some)
        .map_err(|error| vec![error])
}
#[cfg(test)]
thread_local! { pub(super) static CHECK_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

#[cfg(test)]
mod tests;

/// The original snapshots are borrowed; the module, Calls and table are owned.
pub(crate) fn linked_receipt(
    module: &ast::Module,
    calls: &Calls,
    plan: &StandardPlan<'_, '_>,
    maximum: usize,
) -> Result<syntax_receipt::SyntaxReceipt, Diagnostic> {
    let at = plan.sources()[0]
        .source
        .span(0..0)
        .expect("Standard original");
    let fragments = |fragment: &rava_source::SourceFragment| {
        plan.sources().iter().any(|source| {
            source
                .source
                .slice(fragment.span())
                .is_ok_and(|text| std::ptr::eq(text, fragment.text()))
        })
    };
    let mut size = storage::RetainedSize::new(maximum, at, &fragments);
    size.add(size_of::<ast::Module>() + size_of::<Calls>())?;
    syntax_storage::add_module(module, &mut size)?;
    calls_storage::add_calls(calls, &mut size, &|_| {
        Err(invalid(
            "The Standard original linker uses its ordinary domain names.",
            at,
        ))
    })?;
    Ok(syntax_receipt::SyntaxReceipt {
        heap_bytes: size.bytes(),
        peak_bytes: size.peak_bytes(),
    })
}
