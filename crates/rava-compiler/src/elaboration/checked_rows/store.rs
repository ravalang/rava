//! Append-only owners for checked implementations and their complete public families.
use super::{
    families::CommonDependency,
    index::{CheckedFunctionRef, CheckedRowIndex},
    *,
};
use crate::package::local::all_rows::schedule::{RowOriginals, RowSchedule};
use rava_source::{identity::SymbolKey, package_identity::Digest};

pub(super) mod query;

const MAX_ROWS: usize = crate::package::external::MAX_INSTANCES * 64;
const TOKEN_BYTES: usize = 2 * size_of::<usize>();

pub(crate) struct CheckedRowStore<'originals> {
    pub(super) token: Arc<()>,
    pub(super) standard: Option<Box<super::standard::StoredStandard<'originals>>>,
    // Stable checked addresses also preserve the temporary semantic view's identity.
    #[allow(clippy::vec_box)]
    rows: Vec<Box<StoredRow<'originals>>>,
    dependencies: Vec<StoredDependency<'originals>>,
    pub(super) metadata_bytes: usize,
    pub(super) peak_metadata_bytes: usize,
}
struct StoredRow<'originals> {
    summary: CheckedRowSummary<'originals>,
    originals: &'originals RowOriginals<'originals>,
    functions: Vec<usize>,
}
struct StoredDependency<'originals> {
    instance: &'originals Digest,
    rows: Vec<StoredRowId>,
    families: Vec<StoredFamily>,
}
pub(super) struct StoredFamily {
    pub(super) members: Vec<StoredFunction>,
}
#[derive(Clone, Debug)]
pub(crate) struct StoredRowId {
    token: Arc<()>,
    ordinal: usize,
}
#[derive(Clone, Debug)]
pub(in crate::elaboration) struct StoredFunction {
    pub(super) owner: FunctionOwner,
    pub(super) ordinal: usize,
}
#[derive(Clone, Debug)]
pub(crate) struct StoredDependencyId {
    token: Arc<()>,
    ordinal: usize,
}
#[derive(Clone, Debug)]
pub(in crate::elaboration) struct StoredFamilyId {
    pub(super) owner: FamilyOwner,
    pub(super) ordinal: usize,
}
#[derive(Clone, Debug)]
pub(crate) struct StoredStandardId {
    pub(super) token: Arc<()>,
}
#[derive(Clone, Debug)]
pub(super) enum FunctionOwner {
    Local(StoredRowId),
    Standard(StoredStandardId),
}
#[derive(Clone, Debug)]
pub(super) enum FamilyOwner {
    Local(StoredDependencyId),
    Standard(StoredStandardId),
}
macro_rules! receipt {
    ($($ty:ty),+) => {$ (
        impl $ty {
            /// The containing owner admits this header; shared token storage belongs to the store.
            pub(crate) fn metadata_bytes(&self) -> usize { size_of::<Self>() }
        }
    )+};
}
receipt!(StoredRowId, StoredDependencyId, StoredStandardId);
#[cfg(test)]
receipt!(StoredFunction, StoredFamilyId);
pub(super) fn invalid(detail: &str, at: Span) -> Diagnostic {
    interface_concepts::reference_failure("retained checked rows", detail, at)
}
fn row_span(originals: &RowOriginals<'_>) -> Span {
    originals.sources()[0]
        .captured()
        .source()
        .span(0..0)
        .expect("admitted original")
}
pub(super) fn release_vector<T>(budget: &mut Budget, vector: Vec<T>) {
    let bytes = vector.capacity() * size_of::<T>();
    drop(vector);
    budget.release(bytes);
}
impl<'originals> CheckedRowStore<'originals> {
    /// Exact retained owners for original-declaration closure queries.
    pub(in crate::elaboration) fn views(
        &self,
    ) -> impl Iterator<Item = CheckedRowView<'_, 'static>> {
        self.rows
            .iter()
            .map(|row| row.summary.view())
            .chain(self.standard.iter().map(|standard| standard.summary.view()))
    }
    pub(in crate::elaboration) const fn function_query_workspace_bytes() -> usize {
        super::index::query::workspace_bytes()
            + 4 * size_of::<usize>()
            + size_of::<Result<CheckedFunctionRef<'static>, Diagnostic>>()
    }

    pub(in crate::elaboration::checked_rows) const fn family_query_workspace_bytes() -> usize {
        query::workspace_bytes()
    }

    pub(in crate::elaboration) fn function_with_work(
        &self,
        id: &StoredFunction,
        at: Span,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<CheckedFunctionRef<'_>, Diagnostic> {
        charge(8)?;
        let member = match &id.owner {
            FunctionOwner::Local(row) => self
                .row(row, at)?
                .at_ordinal_with_work(id.ordinal, charge)?,
            FunctionOwner::Standard(standard) => self
                .retained_standard(standard, at)?
                .function_with_work(id.ordinal, charge)?,
        };
        member.ok_or_else(|| invalid("The function handle must identify an admitted original body in its exact retained owner.", at))
    }

    pub(crate) fn new(retained_metadata: usize, at: Span) -> Result<Self, Diagnostic> {
        let mut budget = Budget::package(MAXIMUM, at, "retained checked-row metadata bytes");
        budget.reserve(retained_metadata)?;
        budget.reserve(size_of::<Self>() + TOKEN_BYTES + size_of::<Budget>())?;
        let token = Arc::new(());
        budget.release(size_of::<Budget>());
        Ok(Self {
            token,
            standard: None,
            rows: Vec::new(),
            dependencies: Vec::new(),
            metadata_bytes: budget.used() - retained_metadata,
            peak_metadata_bytes: budget.peak() - retained_metadata,
        })
    }
    pub(super) fn budget(&self, external: usize, at: Span) -> Result<Budget, Diagnostic> {
        let mut budget = Budget::package(MAXIMUM, at, "retained checked-row metadata bytes");
        budget.reserve(external)?;
        budget.reserve(self.metadata_bytes)?;
        budget.reserve(size_of::<Budget>())?;
        Ok(budget)
    }
    /// external_metadata excludes this store and the incoming summary. The returned ID is separate.
    pub(crate) fn append(
        &mut self,
        summary: CheckedRowSummary<'originals>,
        originals: &'originals RowOriginals<'originals>,
        external_metadata: usize,
    ) -> Result<StoredRowId, Diagnostic> {
        let at = row_span(originals);
        let mut budget = self.budget(external_metadata, at)?;
        budget.reserve(summary.metadata_bytes())?;
        budget.reserve(size_of::<StoredRowId>())?;
        if self.rows.len() == MAX_ROWS {
            return Err(crate::package::diagnostics::limit(
                "retained checked rows",
                MAX_ROWS as u64,
                MAX_ROWS as u64 + 1,
                Some(at),
            ));
        }
        if self
            .dependencies
            .iter()
            .any(|d| d.instance == originals.row().instance())
            || self.rows.iter().any(|row| {
                row.originals.row().instance() == originals.row().instance()
                    && row.originals.row().name() == originals.row().name()
            })
        {
            return Err(invalid(
                "Each source row is retained once, before its dependency is completed.",
                at,
            ));
        }
        let index = CheckedRowIndex::new(&summary, originals, budget.used())?;
        budget.reserve(index.peak_metadata_bytes())?;
        budget.release(index.peak_metadata_bytes() - index.metadata_bytes());
        // Both old/new pointer buffers and the movable owner coexist until commit.
        let scratch = size_of::<Vec<Box<StoredRow>>>() + size_of::<Box<StoredRow>>();
        budget.reserve(scratch)?;
        budget.reserve(size_of::<StoredRow>() - size_of::<CheckedRowSummary>())?;
        let mut replacement = budget.vector(self.rows.len() + 1)?;
        let functions = index.into_ordinals();
        budget.release(size_of::<CheckedRowIndex>());
        let row = Box::new(StoredRow {
            summary,
            originals,
            functions,
        });
        let id = StoredRowId {
            token: self.token.clone(),
            ordinal: self.rows.len(),
        };
        // Everything below transfers already-admitted owners and cannot fail.
        replacement.append(&mut self.rows);
        replacement.push(row);
        let old = std::mem::replace(&mut self.rows, replacement);
        release_vector(&mut budget, old);
        budget.release(scratch + size_of::<Budget>());
        self.metadata_bytes = budget.used() - external_metadata - id.metadata_bytes();
        self.peak_metadata_bytes = budget.peak() - external_metadata;
        Ok(id)
    }
    pub(crate) fn complete_dependency(
        &mut self,
        schedule: &RowSchedule<'originals>,
        instance: &'originals Digest,
        rows: &[StoredRowId],
        external_metadata: usize,
    ) -> Result<StoredDependencyId, Diagnostic> {
        let at = schedule
            .manifest_source(instance)?
            .span(0..0)
            .expect("manifest span");
        let mut budget = self.budget(external_metadata, at)?;
        budget.reserve(size_of::<StoredDependencyId>())?;
        if rows.len() > 64 {
            return Err(crate::package::diagnostics::limit(
                "retained dependency rows",
                64,
                rows.len() as u64,
                Some(at),
            ));
        }
        if self.dependencies.len() >= crate::package::external::MAX_INSTANCES {
            return Err(crate::package::diagnostics::limit(
                "retained checked dependencies",
                crate::package::external::MAX_INSTANCES as u64,
                self.dependencies.len() as u64 + 1,
                Some(at),
            ));
        }
        if self
            .dependencies
            .iter()
            .any(|dependency| dependency.instance == instance)
        {
            return Err(invalid("Each checked dependency is completed once.", at));
        }
        let scratch = size_of::<Vec<CheckedRowIndex>>()
            + size_of::<Vec<&CheckedRowIndex>>()
            + size_of::<Vec<StoredDependency>>();
        budget.reserve(scratch)?;
        let mut indexes = budget.vector(rows.len())?;
        for id in rows {
            indexes.push(self.row(id, at)?);
        }
        let mut references = budget.vector(indexes.len())?;
        references.extend(indexes.iter());
        let common = CommonDependency::new(schedule, instance, &references, budget.used())?;
        budget.reserve(common.peak_metadata_bytes())?;
        budget.release(common.peak_metadata_bytes() - common.metadata_bytes());
        let common_bytes = common.metadata_bytes();
        budget.reserve(size_of::<StoredDependency>())?;
        let mut retained_rows = budget.vector(rows.len())?;
        retained_rows.extend(rows.iter().cloned());
        let mut families = budget.vector(common.families().len())?;
        for family in common.families() {
            let mut members = budget.vector(family.members().len())?;
            for ((member, index), id) in family.members().iter().zip(&indexes).zip(rows) {
                let ordinal = index.ordinal(*member).ok_or_else(|| {
                    invalid(
                        "A family member needs its exact retained row and original derivation.",
                        at,
                    )
                })?;
                members.push(StoredFunction {
                    owner: FunctionOwner::Local(id.clone()),
                    ordinal,
                });
            }
            families.push(StoredFamily { members });
        }
        let mut replacement = budget.vector(self.dependencies.len() + 1)?;
        let dependency = StoredDependency {
            instance,
            rows: retained_rows,
            families,
        };
        drop(common);
        budget.release(common_bytes);
        release_vector(&mut budget, references);
        release_vector(&mut budget, indexes);
        let id = StoredDependencyId {
            token: self.token.clone(),
            ordinal: self.dependencies.len(),
        };
        replacement.append(&mut self.dependencies);
        replacement.push(dependency);
        release_vector(
            &mut budget,
            std::mem::replace(&mut self.dependencies, replacement),
        );
        // The dependency's temporary inline owner has moved into the admitted vector.
        budget.release(size_of::<StoredDependency>() + scratch + size_of::<Budget>());
        self.metadata_bytes = budget.used() - external_metadata - id.metadata_bytes();
        self.peak_metadata_bytes = budget.peak() - external_metadata;
        Ok(id)
    }
    fn retained_row(
        &self,
        id: &StoredRowId,
        at: Span,
    ) -> Result<&StoredRow<'originals>, Diagnostic> {
        if !Arc::ptr_eq(&self.token, &id.token) {
            return Err(invalid(
                "The row handle belongs to another checked store.",
                at,
            ));
        }
        self.rows
            .get(id.ordinal)
            .map(Box::as_ref)
            .ok_or_else(|| invalid("The row handle must identify a retained checked row.", at))
    }
    fn dependency(
        &self,
        id: &StoredDependencyId,
        at: Span,
    ) -> Result<&StoredDependency<'originals>, Diagnostic> {
        if !Arc::ptr_eq(&self.token, &id.token) {
            return Err(invalid(
                "The dependency handle belongs to another checked store.",
                at,
            ));
        }
        self.dependencies.get(id.ordinal).ok_or_else(|| {
            invalid(
                "The dependency handle must identify a completed dependency.",
                at,
            )
        })
    }
    pub(crate) fn row(
        &self,
        id: &StoredRowId,
        at: Span,
    ) -> Result<CheckedRowIndex<'_, 'originals>, Diagnostic> {
        let row = self.retained_row(id, at)?;
        Ok(CheckedRowIndex::borrowed(
            &row.summary,
            row.originals,
            &row.functions,
        ))
    }
    pub(in crate::elaboration) fn function(
        &self,
        id: &StoredFunction,
        at: Span,
    ) -> Result<CheckedFunctionRef<'_>, Diagnostic> {
        match &id.owner {
            FunctionOwner::Local(row) => self.row(row, at)?.at_ordinal(id.ordinal).ok_or_else(|| invalid("The function handle must identify an admitted original body in its retained row.", at)),
            FunctionOwner::Standard(standard) => self.retained_standard(standard, at)?.function(id.ordinal).ok_or_else(|| invalid("The function handle must identify an admitted Standard body.", at)),
        }
    }
    /// Scalar owner/ordinal validation supplies the index bound before the
    /// caller admits its key search. `function` still validates exact membership.
    #[cfg(test)]
    pub(in crate::elaboration) fn function_lookup_count(
        &self,
        id: &StoredFunction,
        at: Span,
    ) -> Result<usize, Diagnostic> {
        let (checker, count) = match &id.owner {
            FunctionOwner::Local(id) => {
                let row = self.retained_row(id, at)?;
                (&row.summary.checker, row.functions.len())
            }
            FunctionOwner::Standard(id) => {
                let standard = self.retained_standard(id, at)?;
                (&standard.summary.checker, standard.function_index_len())
            }
        };
        if checker
            .functions
            .get(id.ordinal)
            .and_then(Option::as_ref)
            .and_then(|function| function.source_origin.as_ref())
            .is_none()
        {
            return Err(invalid(
                "The lookup bound needs a retained original function ordinal.",
                at,
            ));
        }
        Ok(count)
    }
    /// Convert an admitted borrowed member only through its exact stored source row.
    #[cfg(test)]
    pub(in crate::elaboration) fn retain_function(
        &self,
        row: &StoredRowId,
        member: CheckedFunctionRef<'_>,
        at: Span,
        external_metadata: usize,
    ) -> Result<StoredFunction, Diagnostic> {
        let mut budget = self.budget(external_metadata, at)?;
        budget.reserve(size_of::<StoredFunction>() + size_of::<CheckedRowIndex>())?;
        let ordinal = self.row(row, at)?.ordinal(member).ok_or_else(|| {
            invalid(
                "The checked function and retained row must share one original authority.",
                at,
            )
        })?;
        Ok(StoredFunction {
            owner: FunctionOwner::Local(row.clone()),
            ordinal,
        })
    }
    pub(super) fn family_key<'a>(&'a self, family: &'a StoredFamily) -> &'a SymbolKey {
        let member = &family.members[0];
        let checker = match &member.owner {
            FunctionOwner::Local(row) => &self.rows[row.ordinal].summary.checker,
            FunctionOwner::Standard(_) => {
                &self
                    .standard
                    .as_ref()
                    .expect("stored Standard family")
                    .summary
                    .checker
            }
        };
        &checker.functions[member.ordinal]
            .as_ref()
            .expect("stored checked family")
            .source_origin
            .as_ref()
            .expect("admitted declaration")
            .declaration
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn family(
        &self,
        dependency: &StoredDependencyId,
        key: &SymbolKey,
        at: Span,
        external_metadata: usize,
    ) -> Result<Option<StoredFamilyId>, Diagnostic> {
        let mut budget = self.budget(external_metadata, at)?;
        let dependency_row = self.dependency(dependency, at)?;
        let Ok(ordinal) = dependency_row
            .families
            .binary_search_by(|family| self.family_key(family).cmp(key))
        else {
            return Ok(None);
        };
        budget.reserve(size_of::<StoredFamilyId>())?;
        Ok(Some(StoredFamilyId {
            owner: FamilyOwner::Local(dependency.clone()),
            ordinal,
        }))
    }
    pub(in crate::elaboration::checked_rows) fn family_with_work(
        &self,
        dependency: &StoredDependencyId,
        key: &SymbolKey,
        at: Span,
        external_metadata: usize,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Option<StoredFamilyId>, Diagnostic> {
        charge(5)?;
        let mut budget = self.budget(external_metadata, at)?;
        budget.reserve(query::workspace_bytes())?;
        let dependency_row = self.dependency(dependency, at)?;
        let Some(ordinal) = query::find(self, &dependency_row.families, key, charge)? else {
            return Ok(None);
        };
        budget.reserve(size_of::<StoredFamilyId>())?;
        Ok(Some(StoredFamilyId {
            owner: FamilyOwner::Local(dependency.clone()),
            ordinal,
        }))
    }
    pub(in crate::elaboration) fn members(
        &self,
        family: &StoredFamilyId,
        at: Span,
    ) -> Result<&[StoredFunction], Diagnostic> {
        let families = match &family.owner {
            FamilyOwner::Local(dependency) => &self.dependency(dependency, at)?.families,
            FamilyOwner::Standard(standard) => &self.retained_standard(standard, at)?.families,
        };
        families
            .get(family.ordinal)
            .map(|family| family.members.as_slice())
            .ok_or_else(|| {
                invalid(
                    "The family handle must identify a completed public operation.",
                    at,
                )
            })
    }
    pub(crate) fn common(
        &self,
        dependency: &StoredDependencyId,
        at: Span,
    ) -> Result<&CommonContracts, Diagnostic> {
        let dependency = self.dependency(dependency, at)?;
        Ok(self.retained_row(&dependency.rows[0], at)?.summary.common())
    }
    /// The completed dependency owns this exact canonical row coverage.
    pub(in crate::elaboration) fn dependency_rows(
        &self,
        dependency: &StoredDependencyId,
        at: Span,
    ) -> Result<&[StoredRowId], Diagnostic> {
        Ok(&self.dependency(dependency, at)?.rows)
    }
    /// Borrow a checked row's original inventory for cross-row header comparison.
    pub(in crate::elaboration) fn row_headers<'a>(
        &'a self,
        row: &StoredRowId,
        at: Span,
        external_metadata: usize,
    ) -> Result<headers::CommonHeaderInventory<'a>, Diagnostic> {
        let row = self.retained_row(row, at)?;
        headers::CommonHeaderInventory::new(
            &row.summary,
            row.originals.row().instance(),
            external_metadata.saturating_add(self.metadata_bytes()),
            at,
        )
    }
    pub(crate) fn headers<'a>(
        &'a self,
        dependency: &StoredDependencyId,
        at: Span,
        external_metadata: usize,
    ) -> Result<headers::CommonHeaderInventory<'a>, Diagnostic> {
        let dependency = self.dependency(dependency, at)?;
        let row = self.retained_row(&dependency.rows[0], at)?;
        headers::CommonHeaderInventory::new(
            &row.summary,
            dependency.instance,
            external_metadata.saturating_add(self.metadata_bytes()),
            at,
        )
    }
    pub(crate) fn instance(
        &self,
        dependency: &StoredDependencyId,
        at: Span,
    ) -> Result<&Digest, Diagnostic> {
        Ok(self.dependency(dependency, at)?.instance)
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    /// Includes the returned handle and simultaneous temporary buffers, excluding the caller baseline.
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}
#[cfg(test)]
mod tests;
