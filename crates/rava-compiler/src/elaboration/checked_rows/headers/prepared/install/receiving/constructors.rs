//! A closed sorted batch keeps every constructor owner and original refusal.
use super::*;
use crate::elaboration::checked_rows::headers::state::ImportedNominal;
use std::{
    collections::{BTreeMap, btree_map},
    iter::Peekable,
};

type Values = Vec<(String, usize)>;
type Pair = (String, Values);
type Map = BTreeMap<String, Values>;
struct Entry {
    name: String,
    values: Values,
    at: Span,
    position: usize,
}
type BorrowedFrame<'a> = (
    Peekable<btree_map::Iter<'a, String, Values>>,
    Peekable<std::slice::Iter<'a, Entry>>,
    [Option<&'a str>; 3],
    Option<(usize, Span)>,
    [usize; 12],
    [Ordering; 3],
);
type MovingFrame = (
    Peekable<btree_map::IntoIter<String, Values>>,
    Peekable<std::vec::IntoIter<Entry>>,
    Map,
    Pair,
    Entry,
    [usize; 12],
);
// Pinned CursorMutKey keeps a leaf edge and dormant root/length/allocator
// references. Split/root/edge carriers coexist with the owned incoming iterator.
type AppendFrame = (
    [Map; 2],
    btree_map::IntoIter<String, Values>,
    Option<[usize; 3]>,
    [usize; 3],
    [Option<[usize; 3]>; 2],
    [Pair; 3],
    [usize; 16],
);
// Pinned stable sort allocates these stack carriers before recognizing a run.
const WORKSPACE: usize = size_of::<BorrowedFrame<'static>>()
    + size_of::<MovingFrame>()
    + size_of::<AppendFrame>()
    + size_of::<Vec<Entry>>()
    + size_of::<Vec<Pair>>()
    + size_of::<[usize; 66]>()
    + size_of::<[u8; 66]>()
    + 4096
    + align_of::<Pair>()
    + size_of::<Result<(), Diagnostic>>()
    + size_of::<Result<usize, Diagnostic>>();

pub(super) fn install(
    map: &mut Map,
    nominals: &[ImportedNominal],
    budget: &mut Budget,
    work: &mut Work,
) -> Result<(), Diagnostic> {
    budget.reserve(WORKSPACE)?;
    work.step(nominals.len().saturating_add(1))?;
    let count = nominals.iter().fold(0usize, |total, nominal| {
        total.saturating_add(match &nominal.concept.members {
            CheckedMembers::Variant(cases) => cases.len(),
            _ => 0,
        })
    });
    if count == 0 {
        budget.release(WORKSPACE);
        return Ok(());
    }
    let mut incoming = budget.vector(count)?;
    for nominal in nominals {
        let CheckedMembers::Variant(cases) = &nominal.concept.members else {
            continue;
        };
        for (ordinal, (case, _, _)) in cases.iter().enumerate() {
            work.step(
                nominal
                    .name
                    .len()
                    .saturating_add(case.len())
                    .saturating_add(5),
            )?;
            let length = nominal
                .name
                .len()
                .saturating_add(case.len())
                .saturating_add(1);
            budget.reserve(length)?;
            let mut name = String::new();
            name.try_reserve_exact(length)
                .map_err(|_| budget.failure(MAXIMUM + 1))?;
            budget.reserve(name.capacity().saturating_sub(length))?;
            name.push_str(&nominal.name);
            name.push('.');
            name.push_str(case);
            let mut values = budget.vector(1)?;
            values.push((copied(&nominal.name, budget, work)?, ordinal));
            incoming.push(Entry {
                name,
                values,
                at: nominal.name_span,
                position: incoming.len(),
            });
        }
    }
    build(map, incoming, budget, work)?;
    budget.release(WORKSPACE);
    Ok(())
}

fn text(a: &str, b: &str, work: &mut Work) -> Result<Ordering, Diagnostic> {
    crate::package::local::LinkedSymbols::compare_text_with_work(a, b, &mut |n| work.step(n))
}
fn collision(at: Span) -> Diagnostic {
    invalid(
        "An imported constructor keeps one exact receiving owner.",
        at,
    )
}
fn first_failure(failure: &mut Option<(usize, Span)>, entry: &Entry) {
    if failure.is_none_or(|(position, _)| entry.position < position) {
        *failure = Some((entry.position, entry.at));
    }
}
fn nodes(count: usize) -> usize {
    1 + count.saturating_sub(1) / 5
}
fn traversal(count: usize) -> usize {
    // Pinned B-tree iteration yields each KV once and crosses each child edge
    // down/up at most once. Include initial descent and final node disposal.
    8 * (count + 2 * nodes(count) + 2)
}
fn levels(count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let mut result = 1;
    let mut minimum = 11usize;
    while count >= minimum {
        result += 1;
        let Some(next) = minimum.checked_mul(6).and_then(|n| n.checked_add(5)) else {
            break;
        };
        minimum = next;
    }
    result
}
fn native_compare(a: &str, b: &str, work: &mut Work) -> Result<(), Diagnostic> {
    work.step(a.len().saturating_add(b.len()).saturating_add(2))
}
fn sort(entries: &mut [Entry], work: &mut Work) -> Result<(), Diagnostic> {
    fn compare(a: &Entry, b: &Entry, work: &mut Work) -> Result<Ordering, Diagnostic> {
        let order = text(&a.name, &b.name, work)?;
        work.step(1)?;
        Ok(order.then_with(|| a.position.cmp(&b.position)))
    }
    fn swap(entries: &mut [Entry], a: usize, b: usize, work: &mut Work) -> Result<(), Diagnostic> {
        work.step(3 * size_of::<Entry>().div_ceil(size_of::<usize>()) + 1)?;
        entries.swap(a, b);
        Ok(())
    }
    fn sift(
        entries: &mut [Entry],
        mut root: usize,
        end: usize,
        work: &mut Work,
    ) -> Result<(), Diagnostic> {
        loop {
            work.step(5)?;
            let left = root.saturating_mul(2).saturating_add(1);
            if left >= end {
                return Ok(());
            }
            let right = left + 1;
            let child = if right < end
                && compare(&entries[left], &entries[right], work)? == Ordering::Less
            {
                right
            } else {
                left
            };
            if compare(&entries[root], &entries[child], work)? != Ordering::Less {
                return Ok(());
            }
            swap(entries, root, child, work)?;
            root = child;
        }
    }
    work.step(2)?;
    for root in (0..entries.len() / 2).rev() {
        sift(entries, root, entries.len(), work)?;
    }
    for end in (1..entries.len()).rev() {
        swap(entries, 0, end, work)?;
        sift(entries, 0, end, work)?;
    }
    Ok(())
}

fn preflight(map: &Map, incoming: &[Entry], work: &mut Work) -> Result<(), Diagnostic> {
    work.step(4)?;
    let mut failure = None;
    for pair in incoming.windows(2) {
        work.step(8)?;
        // Only incoming keys undergo the native ascending sort and dedup passes.
        native_compare(&pair[0].name, &pair[1].name, work)?;
        native_compare(&pair[0].name, &pair[1].name, work)?;
        if text(&pair[0].name, &pair[1].name, work)? == Ordering::Equal {
            first_failure(&mut failure, &pair[1]);
        }
    }
    if map.is_empty() {
        return match failure {
            Some((_, at)) => Err(collision(at)),
            None => Ok(()),
        };
    }
    let height = levels(map.len().saturating_add(incoming.len()));
    work.step(8 * levels(map.len()) + 4)?;
    let (minimum, _) = map.first_key_value().unwrap();
    if text(&incoming.last().unwrap().name, minimum, work)? == Ordering::Less {
        // Every incoming key precedes every local key. The initial lower-bound
        // search compares one first key per level, then the monotone cursor
        // compares the same original minimum for every incoming insertion.
        work.step(
            levels(map.len())
                .saturating_mul(incoming[0].name.len().saturating_mul(2).saturating_add(2)),
        )?;
        work.step(8 * levels(map.len()) + 8)?;
        for entry in incoming {
            work.step(8 * height + 8)?;
            native_compare(minimum, &entry.name, work)?;
        }
        return match failure {
            Some((_, at)) => Err(collision(at)),
            None => Ok(()),
        };
    }
    // General native append starts with one lower-bound search, skipping keys
    // below the first incoming name. This whole borrowed preflight also checks
    // those keys; its extra comparison prepayments are conservative.
    work.tree_name_lookup(map.len(), &incoming[0].name)?;
    work.step(8 * levels(map.len()) + 8)?;
    work.step(traversal(map.len()) + incoming.len() + 2)?;
    let mut local = map.iter().peekable();
    let mut added = incoming.iter().peekable();
    loop {
        work.step(6)?;
        match (local.peek(), added.peek()) {
            (Some((a, _)), Some(b)) => {
                // Peek may ascend and next may descend through the growing
                // local tree; no local String or Values backing is copied.
                work.step(24 * height + 12)?;
                native_compare(a, &b.name, work)?;
                match text(a, &b.name, work)? {
                    Ordering::Less => {
                        local.next();
                    }
                    Ordering::Greater => {
                        added.next();
                    }
                    Ordering::Equal => {
                        first_failure(&mut failure, b);
                        local.next();
                        added.next();
                    }
                }
            }
            (_, None) => break,
            (None, Some(_)) => {
                work.step(8 * height + 8)?;
                added.next();
            }
        }
    }
    if let Some((_, at)) = failure {
        return Err(collision(at));
    }
    Ok(())
}

fn build(
    map: &mut Map,
    mut incoming: Vec<Entry>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<(), Diagnostic> {
    if incoming.is_empty() {
        let backing = incoming.capacity() * size_of::<Entry>();
        drop(incoming);
        budget.release(backing);
        return Ok(());
    }
    sort(&mut incoming, work)?;
    preflight(map, &incoming, work)?;
    work.step(4)?;
    let count = incoming.len();
    let total = map.len().saturating_add(count);
    let local_empty = map.is_empty();
    let mut rows = budget.vector::<Pair>(count)?;
    let row_bytes = rows.capacity() * size_of::<Pair>();
    let incoming_bytes = incoming.capacity() * size_of::<Entry>();
    let scratch_count = if count <= 20 {
        0
    } else {
        (count - count / 2)
            .max(count.min(8_000_000 / size_of::<Pair>()))
            .max(48)
    };
    let scratch_bytes = scratch_count * size_of::<Pair>();
    let temporary_nodes = tree::<String, Values>(count);
    // On an empty local map, the incoming node receipt becomes the retained
    // map receipt after native swap. Otherwise admit the complete growing tree
    // beside the existing baseline and temporary incoming nodes.
    let growing_nodes = if local_empty {
        0
    } else {
        tree::<String, Values>(total)
    };
    budget.reserve(
        scratch_bytes
            .saturating_add(temporary_nodes)
            .saturating_add(growing_nodes),
    )?;
    let pair_words = size_of::<Pair>().div_ceil(size_of::<usize>());
    let entry_words = size_of::<Entry>().div_ceil(size_of::<usize>());
    let new_nodes = nodes(count);
    // Only the incoming rows move through native Vec sorting and bulk build.
    work.step(count * (3 * pair_words + 12) + count * 3 * entry_words + 8)?;
    work.step(4 * count.saturating_sub(1) + 4)?;
    work.step(8 * (count + 2 * new_nodes + 2) + 10 * new_nodes * pair_words)?;
    if !local_empty {
        work.step(traversal(count))?;
        // Each insert can split one node at each level and create one root.
        // Eleven complete pair read/writes plus promoted pair moves, twelve
        // internal edge moves/parent repairs and scalar controls cover node.rs.
        let per_level = 2 * 11 * pair_words + 3 * pair_words + 2 * 12 + 2 * 12 + 24;
        work.step(count * levels(total) * per_level + count * (3 * pair_words + 12) + 8)?;
    }
    // Every fallible admission is complete before original local publication.
    let added = incoming.into_iter();
    for entry in added {
        rows.push((entry.name, entry.values));
    }
    budget.release(incoming_bytes);
    let mut added: Map = rows.into_iter().collect();
    budget.release(row_bytes.saturating_add(scratch_bytes));
    map.append(&mut added);
    drop(added);
    if !local_empty {
        budget.release(temporary_nodes);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
