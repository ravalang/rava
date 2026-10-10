//! Exact longest body path requires distinct owners and complete acyclicity.
use super::*;

// The three graph vectors coexist with bounded edge/cursor borrows and the
// helper return. All backing is admitted separately at its actual capacity.
type Workspace<'a> = (
    [Vec<usize>; 3],
    std::ops::Range<usize>,
    std::slice::Iter<'a, TransferKey>,
    [usize; 12], // count/target/position/root/longest/edge/length/degree cursors
    &'a TaskWorklist<'a, 'a>,
    Option<&'a Entry<'a, 'a>>,
    &'a TransferKey,
    [&'a mut [usize]; 2],
    &'a mut Vec<usize>,
    &'a mut Transaction,
    Result<bool, Diagnostic>,
);

pub(super) fn try_acyclic(
    graph: &TaskWorklist<'_, '_>,
    target: Option<usize>,
    target_owner: usize,
    caller: usize,
    tx: &mut Transaction,
) -> Result<bool, Diagnostic> {
    tx.tick(1)?;
    let count = graph.entries.len() + usize::from(target.is_none());
    let owners = graph.owners.len() + usize::from(target_owner == graph.owners.len());
    // Every existing entry has one canonical owner and owners contains exactly
    // the represented bodies. Equal prospective counts therefore prove injection.
    if count != owners {
        return Ok(false);
    }
    tx.reserve(size_of::<Workspace<'_>>())?;
    let result = check(
        graph,
        target.unwrap_or(graph.entries.len()),
        caller,
        count,
        tx,
    );
    tx.release(size_of::<Workspace<'_>>());
    result
}

fn check(
    graph: &TaskWorklist<'_, '_>,
    target: usize,
    caller: usize,
    count: usize,
    tx: &mut Transaction,
) -> Result<bool, Diagnostic> {
    let mut degrees = tx.indices(count)?;
    let mut lengths = tx.indices(count)?;
    let mut ready = tx.indices(count)?;
    for index in 0..count {
        tx.tick(4)?;
        let ordinary = graph
            .entries
            .get(index)
            .map_or(0, |entry| entry.callers.len());
        let degree = ordinary + usize::from(index == target);
        degrees.push(degree);
        lengths.push(1);
        if degree == 0 {
            ready.push(index);
        }
    }
    let mut position = 0;
    let mut longest = 0;
    while position < ready.len() {
        tx.tick(3)?;
        let from = ready[position];
        longest = longest.max(lengths[from]);
        if let Some(entry) = graph.entries.get(from) {
            for key in &entry.callees {
                tx.lookup(graph.index.len())?;
                let to = *graph.index.get(key).ok_or_else(|| failure(tx.at))?;
                edge(from, to, &mut degrees, &mut lengths, &mut ready, tx)?;
            }
        }
        if from == caller {
            edge(from, target, &mut degrees, &mut lengths, &mut ready, tx)?;
        }
        position += 1;
    }
    // Capped lengths never bypass complete cycle detection: an unprocessed
    // component goes through the original exact target-specific path walk.
    tx.tick(1)?;
    let acyclic = position == count;
    let bytes = (degrees.capacity() + lengths.capacity() + ready.capacity()) * size_of::<usize>();
    drop((degrees, lengths, ready));
    tx.release(bytes);
    if acyclic && longest > 64 {
        return Err(type_diagnostics::limit(
            "task capture call depth",
            64,
            65,
            "R058",
            tx.at,
        ));
    }
    Ok(acyclic)
}

fn edge(
    from: usize,
    to: usize,
    degrees: &mut [usize],
    lengths: &mut [usize],
    ready: &mut Vec<usize>,
    tx: &mut Transaction,
) -> Result<(), Diagnostic> {
    tx.tick(4)?;
    lengths[to] = lengths[to].max(lengths[from].saturating_add(1).min(65));
    degrees[to] = degrees[to].checked_sub(1).ok_or_else(|| failure(tx.at))?;
    if degrees[to] == 0 {
        tx.tick(1)?;
        // Each prospective entry becomes ready once; count was admitted above.
        ready.push(to);
    }
    Ok(())
}
