//! Common contracts and the complete checked implementation family of each operation.
mod signature;
use super::{
    index::{CheckedFunctionRef, CheckedRowIndex},
    *,
};
use crate::package::{interface::common::CommonRows, local::all_rows::schedule::RowSchedule};
use rava_source::{identity::SymbolKey, package_identity::Digest};

pub(crate) struct CommonDependency<'a, 'originals> {
    _instance: &'a Digest,
    _rows: &'a [&'a CheckedRowIndex<'a, 'originals>],
    families: Vec<FunctionFamily<'a>>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
pub(in crate::elaboration) struct FunctionFamily<'a> {
    declaration: &'a SymbolKey,
    members: Vec<CheckedFunctionRef<'a>>,
    borrowed_parameters: &'a BTreeSet<String>,
}
fn invalid(detail: &str, span: Span) -> Diagnostic {
    interface_concepts::reference_failure("common implementation family", detail, span)
}
fn clipped(value: &str, maximum: usize) -> &str {
    let mut end = value.len().min(maximum);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}
impl<'a, 'originals> CommonDependency<'a, 'originals> {
    /// The complete caller baseline includes the schedule, rows, source owners and input slice.
    pub(crate) fn new(
        schedule: &RowSchedule<'originals>,
        instance: &'a Digest,
        rows: &'a [&'a CheckedRowIndex<'a, 'originals>],
        retained_metadata: usize,
    ) -> Result<Self, Diagnostic> {
        let source = schedule.manifest_source(instance)?;
        let at = source.span(0..0).expect("original manifest span");
        let mut expected = schedule.row_names(instance)?;
        for row in rows {
            if row.instance() != instance || expected.next() != Some(row.row_name()) {
                return Err(invalid(
                    "The checked rows must cover this instance's complete source rows in canonical order.",
                    at,
                ));
            }
        }
        if expected.next().is_some() || rows.is_empty() {
            return Err(invalid(
                "The common dependency needs every declared source row exactly once.",
                at,
            ));
        }
        let mut budget = Budget::package(MAXIMUM, at, "common implementation metadata bytes");
        budget.reserve(retained_metadata)?;
        budget.reserve(size_of::<Self>())?;
        let first = rows[0];
        for row in &rows[1..] {
            if first.module_owners().count() != row.module_owners().count() {
                return Err(invalid(
                    "Each implementation row needs the same complete module inventory.",
                    at,
                ));
            }
            for owner in first.module_owners() {
                first.common().compare_module(
                    row.common(),
                    owner,
                    CommonRows {
                        expected: first.row_name(),
                        observed: row.row_name(),
                    },
                    budget.remaining(),
                )?;
            }
        }
        let roots = headers::OperationRoots::new(first, budget.used(), at)?;
        budget.reserve(roots.peak_metadata_bytes())?;
        budget.release(roots.peak_metadata_bytes() - roots.metadata_bytes());
        let mut families = budget.vector::<FunctionFamily<'a>>(roots.entries.len())?;
        for &(declaration, derivation) in &roots.entries {
            let member = first.function(declaration, &derivation).ok_or_else(|| {
                invalid(
                    "A semantic operation needs its exact checked implementation body.",
                    at,
                )
            })?;
            let borrowed_parameters = member.borrowed_parameters()?;
            let mut members = budget.vector(rows.len())?;
            members.push(member);
            families.push(FunctionFamily {
                declaration,
                members,
                borrowed_parameters,
            });
        }
        let root_bytes = roots.metadata_bytes();
        drop(roots);
        budget.release(root_bytes);
        families.sort_unstable_by(|left, right| left.declaration.cmp(right.declaration));
        if families
            .windows(2)
            .any(|pair| pair[0].declaration == pair[1].declaration)
        {
            return Err(invalid(
                "Each semantic declaration needs one implementation family.",
                at,
            ));
        }
        for (row_number, row) in rows.iter().enumerate().skip(1) {
            let mut count = 0;
            let roots = headers::OperationRoots::new(row, budget.used(), at)?;
            budget.reserve(roots.peak_metadata_bytes())?;
            budget.release(roots.peak_metadata_bytes() - roots.metadata_bytes());
            for &(declaration, derivation) in &roots.entries {
                let index = families
                    .binary_search_by(|family| family.declaration.cmp(declaration))
                    .map_err(|_| {
                        invalid(
                            "Every row must retain the same semantic operation identities.",
                            at,
                        )
                    })?;
                let family = &mut families[index];
                let member = row.function(declaration, &derivation).ok_or_else(|| {
                    invalid(
                        "A semantic operation needs its exact checked implementation body.",
                        at,
                    )
                })?;
                if family.members.len() != row_number {
                    return Err(invalid(
                        "Each row must contribute exactly one body to a semantic family.",
                        member.origin().declaration_span,
                    ));
                }
                signature::compare(
                    family.members[0],
                    member,
                    first.row_name(),
                    row.row_name(),
                    &mut budget,
                )?;
                let borrowed = member.borrowed_parameters()?;
                if borrowed != family.borrowed_parameters {
                    // Two bounded names, one label and the registered explanation's copies.
                    budget.reserve(32 * 1024)?;
                    let label = family
                        .borrowed_parameters
                        .symmetric_difference(borrowed)
                        .next()
                        .unwrap();
                    let component =
                        format!("borrowing mode for parameter `{}`", clipped(label, 128));
                    return Err(crate::package::diagnostics::interface_mismatch(
                        clipped(
                            family
                                .declaration
                                .name
                                .last()
                                .map(String::as_str)
                                .unwrap_or("declaration"),
                            512,
                        ),
                        clipped(first.row_name().unwrap_or("fixed source"), 128),
                        clipped(row.row_name().unwrap_or("fixed source"), 128),
                        &component,
                        if family.borrowed_parameters.contains(label) {
                            "borrowed"
                        } else {
                            "consumed"
                        },
                        if borrowed.contains(label) {
                            "borrowed"
                        } else {
                            "consumed"
                        },
                        family.members[0].origin().declaration_span,
                        member.origin().declaration_span,
                    ));
                }
                family.members.push(member);
                count += 1;
            }
            let root_bytes = roots.metadata_bytes();
            drop(roots);
            budget.release(root_bytes);
            if count != families.len() {
                return Err(invalid(
                    "Every row must retain the complete semantic operation inventory.",
                    at,
                ));
            }
        }
        Ok(Self {
            _instance: instance,
            _rows: rows,
            families,
            metadata_bytes: budget.used() - retained_metadata,
            peak_metadata_bytes: budget.peak() - retained_metadata,
        })
    }
    pub(super) fn families(&self) -> &[FunctionFamily<'_>] {
        &self.families
    }
    #[cfg(test)]
    pub(crate) fn instance(&self) -> &Digest {
        self._instance
    }
    #[cfg(test)]
    pub(crate) fn rows(&self) -> &[&CheckedRowIndex<'_, '_>] {
        self._rows
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn family(
        &self,
        declaration: &SymbolKey,
    ) -> Option<&FunctionFamily<'_>> {
        self.families
            .binary_search_by(|family| family.declaration.cmp(declaration))
            .ok()
            .map(|index| &self.families[index])
    }
    #[cfg(test)]
    pub(crate) fn common(&self) -> &CommonContracts {
        self._rows[0].common()
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}
impl FunctionFamily<'_> {
    #[cfg(test)]
    pub(in crate::elaboration) fn declaration(&self) -> &SymbolKey {
        self.declaration
    }
    pub(in crate::elaboration) fn members(&self) -> &[CheckedFunctionRef<'_>] {
        &self.members
    }
    #[cfg(test)]
    pub(in crate::elaboration) fn borrowed_parameters(&self) -> &BTreeSet<String> {
        self.borrowed_parameters
    }
}
#[cfg(test)]
mod tests;
