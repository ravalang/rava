//! Move the admitted original collection into one checked table owner.
use super::*;
use rava_core::source_ownership::SourceOwnershipTable;
use std::sync::Arc;

const ARC_CONTROL: usize = 2 * size_of::<usize>();
// Final table Vec headers move from these constructor locals. Hashing and the
// returned Arc handle coexist with both the input and table admission phases.
const WORKSPACE: usize = 3 * size_of::<Vec<usize>>()
    + size_of::<sha2::Sha256>()
    + size_of::<Arc<SourceOwnershipTable>>();

pub(super) fn admit(
    sources: Vec<SourceOwnership>,
    collection_bytes: usize,
    budget: &mut Budget,
) -> Result<Arc<SourceOwnershipTable>, Diagnostic> {
    budget.reserve(WORKSPACE)?;
    let external = budget.used() - collection_bytes;
    // The table's preflight measures these same retained inputs and its indexes.
    // Keep their caller charge live until it returns, and include that charge
    // exactly once in the nested allowance rather than requiring a second copy.
    let allowance = budget.remaining() + collection_bytes;
    let table =
        SourceOwnershipTable::new_with_metadata_limit(sources, allowance).map_err(|error| {
            if let Some((resource, maximum, observed)) = &error.1.budget
                && resource == "source ownership metadata bytes"
            {
                return crate::package::diagnostics::limit(
                    "captured Standard linking metadata bytes",
                    (external + maximum) as u64,
                    (external + observed) as u64,
                    Some(error.1.span.unwrap_or(budget.span())),
                );
            }
            error.at(budget.span()).diagnostic()
        })?;
    budget.release(collection_bytes);
    budget.reserve(table.metadata_bytes())?;
    // Admit the heap header and counters while the inline table remains live.
    budget.reserve(size_of::<SourceOwnershipTable>() + ARC_CONTROL)?;
    let table = Arc::new(table);
    budget.release(size_of::<SourceOwnershipTable>());
    budget.release(WORKSPACE);
    Ok(table)
}

#[cfg(test)]
mod tests;
