//! Bounded borrowed equality for retained task summaries.
use super::*;
use std::{cmp::Ordering, iter::Zip};

pub(super) fn text_order(
    left: &str,
    right: &str,
    budget: &mut Budget,
) -> Result<Ordering, Diagnostic> {
    budget.tick(2)?;
    for index in 0..left.len().min(right.len()) {
        budget.tick(3)?;
        let order = left.as_bytes()[index].cmp(&right.as_bytes()[index]);
        if order != Ordering::Equal {
            return Ok(order);
        }
    }
    budget.tick(2)?;
    Ok(left.len().cmp(&right.len()))
}

pub(super) fn site_order(
    left: &CellSite,
    right: &CellSite,
    budget: &mut Budget,
) -> Result<Ordering, Diagnostic> {
    budget.tick(1)?;
    let order = left.allocation.cmp(&right.allocation);
    if order != Ordering::Equal {
        return Ok(order);
    }
    for (a, b) in left.calls.iter().zip(&right.calls) {
        budget.tick(1)?;
        let order = a.cmp(b);
        if order != Ordering::Equal {
            return Ok(order);
        }
    }
    let order = left
        .calls
        .len()
        .cmp(&right.calls.len())
        .then_with(|| left.owner.cmp(&right.owner));
    if order != Ordering::Equal {
        return Ok(order);
    }
    budget.tick(5)?;
    Ok(left.context.cmp(&right.context))
}

fn formals(
    left: &FormalSet<'_, '_>,
    right: &FormalSet<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    check_formals(left, budget)?;
    check_formals(right, budget)?;
    budget.tick(1)?;
    if left.encounter.len() != right.encounter.len() {
        return Ok(false);
    }
    for atom in &left.encounter {
        check_formal(*atom, budget)?;
        budget.formal_lookup(right.membership.len())?;
        if !right.membership.contains(&atom.key()) {
            return Ok(false);
        }
    }
    Ok(true)
}

struct Frame<'input, 'a, 'm> {
    fields: Zip<
        btree_map::Iter<'input, String, Value<'a, 'm>>,
        btree_map::Iter<'input, String, Value<'a, 'm>>,
    >,
    items: Zip<slice::Iter<'input, Value<'a, 'm>>, slice::Iter<'input, Value<'a, 'm>>>,
    closures: Zip<slice::Iter<'input, Closure<'a, 'm>>, slice::Iter<'input, Closure<'a, 'm>>>,
    captures: Option<
        Zip<
            btree_map::Iter<'input, usize, Value<'a, 'm>>,
            btree_map::Iter<'input, usize, Value<'a, 'm>>,
        >,
    >,
    generics: Zip<slice::Iter<'input, Value<'a, 'm>>, slice::Iter<'input, Value<'a, 'm>>>,
}
enum Next<'input, 'a, 'm> {
    Different,
    Done,
    Pair(&'input Value<'a, 'm>, &'input Value<'a, 'm>),
}
impl<'input, 'a, 'm> Frame<'input, 'a, 'm> {
    fn new<const ORDERED: bool>(
        left: &'input Value<'a, 'm>,
        right: &'input Value<'a, 'm>,
        depth: usize,
        budget: &mut Budget,
    ) -> Result<Option<Self>, Diagnostic> {
        budget.tick(1)?;
        if depth > MAX_TYPE_DEPTH {
            return Err(budget.failure("task capture type levels", MAX_TYPE_DEPTH, depth));
        }
        if left.local != right.local
            || left.cells.len() != right.cells.len()
            || left.fields.len() != right.fields.len()
            || left.items.len() != right.items.len()
            || left.closures.len() != right.closures.len()
        {
            return Ok(None);
        }
        if !formals(&left.formals, &right.formals, budget)? {
            return Ok(None);
        }
        if ORDERED {
            for (left, right) in left.formals.encounter.iter().zip(&right.formals.encounter) {
                budget.tick(7)?;
                if left.function != right.function
                    || left.ordinal != right.ordinal
                    || left.rigid != right.rigid
                {
                    return Ok(None);
                }
            }
        }
        for (a, b) in left.cells.iter().zip(&right.cells) {
            if site_order(a, b, budget)? != Ordering::Equal {
                return Ok(None);
            }
        }
        Ok(Some(Self {
            fields: left.fields.iter().zip(&right.fields),
            items: left.items.iter().zip(&right.items),
            closures: left.closures.iter().zip(&right.closures),
            captures: None,
            generics: [].iter().zip([].iter()),
        }))
    }
    fn next(&mut self, budget: &mut Budget) -> Result<Next<'input, 'a, 'm>, Diagnostic> {
        if let Some(((a, x), (b, y))) = self.fields.next() {
            return Ok(if text_order(a, b, budget)? == Ordering::Equal {
                Next::Pair(x, y)
            } else {
                Next::Different
            });
        }
        if let Some((a, b)) = self.items.next() {
            return Ok(Next::Pair(a, b));
        }
        loop {
            if let Some(captures) = &mut self.captures
                && let Some(((a, x), (b, y))) = captures.next()
            {
                budget.tick(1)?;
                return Ok(if a == b {
                    Next::Pair(x, y)
                } else {
                    Next::Different
                });
            }
            if let Some((a, b)) = self.generics.next() {
                budget.tick(1)?;
                return Ok(Next::Pair(a, b));
            }
            let Some((a, b)) = self.closures.next() else {
                return Ok(Next::Done);
            };
            budget.tick(1)?;
            if a.function != b.function
                || a.captures.len() != b.captures.len()
                || a.generic_facts.len() != b.generic_facts.len()
            {
                return Ok(Next::Different);
            }
            self.captures = Some(a.captures.iter().zip(&b.captures));
            self.generics = a.generic_facts.iter().zip(&b.generic_facts);
        }
    }
}

fn value_mode<const ORDERED: bool>(
    left: &Value<'_, '_>,
    right: &Value<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    const FIXED: usize = size_of::<Frame<'static, 'static, 'static>>()
        + size_of::<Vec<Frame<'static, 'static, 'static>>>()
        + size_of::<Next<'static, 'static, 'static>>()
        + 4 * size_of::<usize>();
    budget.reserve(FIXED)?;
    let mut frames = Vec::new();
    let result = (|| {
        let Some(root) = Frame::new::<ORDERED>(left, right, 0, budget)? else {
            return Ok(false);
        };
        grow(&mut frames, budget)?;
        frames.push(root);
        while let Some(frame) = frames.last_mut() {
            match frame.next(budget)? {
                Next::Different => return Ok(false),
                Next::Done => {
                    frames.pop();
                }
                Next::Pair(left, right) => {
                    let Some(child) = Frame::new::<ORDERED>(left, right, frames.len(), budget)?
                    else {
                        return Ok(false);
                    };
                    grow(&mut frames, budget)?;
                    frames.push(child);
                }
            }
        }
        Ok(true)
    })();
    let bytes = frames
        .capacity()
        .saturating_mul(size_of::<Frame<'_, '_, '_>>());
    drop(frames);
    budget.release(bytes + FIXED);
    result
}
fn environment_mode<const ORDERED: bool>(
    left: &Environment<'_, '_>,
    right: &Environment<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    budget.tick(1)?;
    if left.len() != right.len() {
        return Ok(false);
    }
    for ((a, x), (b, y)) in left.iter().zip(right) {
        budget.tick(1)?;
        if a != b || !value_mode::<ORDERED>(x, y, budget)? {
            return Ok(false);
        }
    }
    Ok(true)
}
pub(super) fn closure(
    left: &Closure<'_, '_>,
    right: &Closure<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    budget.tick(1)?;
    Ok(left.function == right.function
        && environment(&left.captures, &right.captures, budget)?
        && generic_facts(&left.generic_facts, &right.generic_facts, budget)?)
}
fn generic_facts_mode<const ORDERED: bool>(
    left: &GenericFacts<'_, '_>,
    right: &GenericFacts<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    budget.tick(1)?;
    if left.len() != right.len() {
        return Ok(false);
    }
    for (left, right) in left.iter().zip(right) {
        budget.tick(1)?;
        if !value_mode::<ORDERED>(left, right, budget)? {
            return Ok(false);
        }
    }
    Ok(true)
}
fn store_mode<const ORDERED: bool>(
    left: &CellStore<'_, '_>,
    right: &CellStore<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    budget.tick(1)?;
    if left.len() != right.len() {
        return Ok(false);
    }
    for ((a, x), (b, y)) in left.iter().zip(right) {
        if site_order(a, b, budget)? != Ordering::Equal
            || x.multiple != y.multiple
            || !value_mode::<ORDERED>(&x.contents, &y.contents, budget)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn value(
    left: &Value<'_, '_>,
    right: &Value<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    value_mode::<false>(left, right, budget)
}
pub(super) fn exact_value(
    left: &Value<'_, '_>,
    right: &Value<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    value_mode::<true>(left, right, budget)
}

pub(super) fn environment(
    left: &Environment<'_, '_>,
    right: &Environment<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    environment_mode::<false>(left, right, budget)
}
pub(super) fn exact_environment(
    left: &Environment<'_, '_>,
    right: &Environment<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    environment_mode::<true>(left, right, budget)
}

pub(super) fn generic_facts(
    left: &GenericFacts<'_, '_>,
    right: &GenericFacts<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    generic_facts_mode::<false>(left, right, budget)
}
pub(super) fn exact_generic_facts(
    left: &GenericFacts<'_, '_>,
    right: &GenericFacts<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    generic_facts_mode::<true>(left, right, budget)
}

pub(super) fn store(
    left: &CellStore<'_, '_>,
    right: &CellStore<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    store_mode::<false>(left, right, budget)
}
pub(super) fn exact_store(
    left: &CellStore<'_, '_>,
    right: &CellStore<'_, '_>,
    budget: &mut Budget,
) -> Result<bool, Diagnostic> {
    store_mode::<true>(left, right, budget)
}
