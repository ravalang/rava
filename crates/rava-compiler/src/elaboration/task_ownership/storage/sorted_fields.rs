//! Bulk construction consumes only proven sorted, unique merge-cursor fields.
use super::*;
use std::{iter::Peekable, mem::MaybeUninit, vec};

type Field<'a, 'm> = (String, Value<'a, 'm>);
type FixedWorkspace<'input, 'a, 'm> = (
    vec::IntoIter<Field<'a, 'm>>,
    Peekable<vec::IntoIter<Field<'a, 'm>>>,
    Vec<Field<'a, 'm>>,
    [Field<'a, 'm>; 2],
    Option<Field<'a, 'm>>,
    slice::Windows<'input, Field<'a, 'm>>,
    Option<&'input [Field<'a, 'm>]>,
    [&'input String; 2],
    BTreeMap<String, Value<'a, 'm>>,
    [usize; 12],
    Result<BTreeMap<String, Value<'a, 'm>>, Diagnostic>,
);
type DriftWorkspace<'scratch, 'a, 'm> = (
    // Pinned stable sort admits the aligned 4 KiB buffer before selecting a
    // heap scratch buffer. Fully sorted input still enters that allocation path.
    [u8; 4096],
    [usize; 66],
    [u8; 66],
    [usize; 24],
    Vec<MaybeUninit<Field<'a, 'm>>>,
    &'scratch mut [MaybeUninit<Field<'a, 'm>>],
);

fn bulk_work(count: usize, budget: &mut Budget) -> Result<usize, Diagnostic> {
    budget.tick(3)?;
    if count == 0 {
        return Ok(4);
    }
    let nodes = 1usize.saturating_add(count.saturating_sub(1) / 5);
    let mut levels = 0usize;
    let mut capacity = 11usize;
    while count > capacity {
        budget.tick(3)?;
        levels += 1;
        capacity = capacity.saturating_mul(12).saturating_add(11);
        if capacity == usize::MAX {
            break;
        }
    }
    // bulk_push visits each pair once, writing into the rightmost leaf without
    // a key search. Node creation/ascent/right-subtree traversal is bounded by
    // the complete node inventory; fix_right_border may move at most eleven
    // key/value and twelve edge slots per level. Include terminal iterator,
    // length, root, allocation and cursor/header controls.
    Ok(12usize
        .saturating_add(count.saturating_mul(16))
        .saturating_add(nodes.saturating_mul(32))
        .saturating_add(levels.saturating_mul(64)))
}

// The caller has already admitted the complete field tree and this exact Vec
// capacity. Its only producer is Frame's sorted unique merging::Map cursor;
// arbitrary written fields must use their existing checked/ordered builder.
pub(super) fn finish<'a, 'm>(
    fields: &mut Vec<Field<'a, 'm>>,
    budget: &mut Budget,
) -> Result<BTreeMap<String, Value<'a, 'm>>, Diagnostic> {
    let fixed = size_of::<FixedWorkspace<'_, '_, '_>>();
    budget.reserve(fixed)?;
    budget.tick(3)?;
    let count = fields.len();
    let vector = fields.capacity().saturating_mul(size_of::<Field<'_, '_>>());
    let scratch = if count > 20 {
        // Rust 1.96 driftsort chooses max(n,48) pairs for these <=16,384-node
        // facts: their complete pair buffer remains below its 8,000,000-byte
        // scaling threshold. The actual scratch remains transient.
        let bytes = size_of::<DriftWorkspace<'_, '_, '_>>()
            .saturating_add(count.max(48).saturating_mul(size_of::<Field<'_, '_>>()));
        budget.reserve(bytes)?;
        bytes
    } else {
        0
    };
    let mut pairs = fields.windows(2);
    loop {
        budget.tick(2)?;
        let Some(pair) = pairs.next() else {
            break;
        };
        budget.tick(4)?;
        let bytes = pair[0].0.len().min(pair[1].0.len());
        // Ascending insertion-sort/driftsort and sorted dedup each compare
        // adjacent names count-1 times. Charge both complete shared byte bounds
        // before std performs those comparisons, even on differing prefixes.
        budget.tick(2usize.saturating_mul(4usize.saturating_add(3 * bytes)))?;
    }
    let work = bulk_work(count, budget)?;
    budget.tick(work)?;
    // Vec::from_iter reuses an unadvanced IntoIter's exact allocation in the
    // pinned toolchain. Sorting and bulk construction are infallible after this
    // point; every input owner stays intact until all admissions above succeed.
    let values = std::mem::take(fields);
    let result = BTreeMap::from_iter(values);
    budget.release(vector.saturating_add(fixed).saturating_add(scratch));
    Ok(result)
}

#[cfg(test)]
mod tests;
