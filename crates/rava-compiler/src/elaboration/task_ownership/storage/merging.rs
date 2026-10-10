//! Borrowed directional merge cursors and sequence duplicate checks.
use super::*;
use std::{cmp::Ordering, collections::btree_set};

pub(super) trait Key: Ord {
    fn order(&self, other: &Self, budget: &mut Budget) -> Result<Ordering, Diagnostic>;
}
impl Key for usize {
    fn order(&self, other: &Self, budget: &mut Budget) -> Result<Ordering, Diagnostic> {
        budget.tick(1)?;
        Ok(self.cmp(other))
    }
}
impl Key for String {
    fn order(&self, other: &Self, budget: &mut Budget) -> Result<Ordering, Diagnostic> {
        equality::text_order(self, other, budget)
    }
}
impl Key for CellSite {
    fn order(&self, other: &Self, budget: &mut Budget) -> Result<Ordering, Diagnostic> {
        equality::site_order(self, other, budget)
    }
}
pub(super) struct Entry<'input, K, V> {
    pub(super) key: &'input K,
    pub(super) left: Option<&'input V>,
    pub(super) right: Option<&'input V>,
}
pub(super) struct Map<'input, K, V> {
    left: Option<btree_map::Iter<'input, K, V>>,
    right: Option<btree_map::Iter<'input, K, V>>,
    a: Option<(&'input K, &'input V)>,
    b: Option<(&'input K, &'input V)>,
}
impl<K, V> Clone for Map<'_, K, V> {
    fn clone(&self) -> Self {
        Self {
            left: self.left.clone(),
            right: self.right.clone(),
            a: self.a,
            b: self.b,
        }
    }
}
impl<'input, K: Key, V> Map<'input, K, V> {
    pub(super) fn new(
        left: Option<&'input BTreeMap<K, V>>,
        right: Option<&'input BTreeMap<K, V>>,
    ) -> Self {
        let mut left = left.map(BTreeMap::iter);
        let mut right = right.map(BTreeMap::iter);
        Self {
            a: left.as_mut().and_then(Iterator::next),
            b: right.as_mut().and_then(Iterator::next),
            left,
            right,
        }
    }
    pub(super) fn next(
        &mut self,
        budget: &mut Budget,
    ) -> Result<Option<Entry<'input, K, V>>, Diagnostic> {
        let order = match (self.a, self.b) {
            (None, None) => return Ok(None),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some((a, _)), Some((b, _))) => a.order(b, budget)?,
        };
        budget.tick(1)?;
        let result = match order {
            Ordering::Less => {
                let (key, value) = self.a.take().expect("left merge entry");
                self.a = self.left.as_mut().and_then(Iterator::next);
                Entry {
                    key,
                    left: Some(value),
                    right: None,
                }
            }
            Ordering::Greater => {
                let (key, value) = self.b.take().expect("right merge entry");
                self.b = self.right.as_mut().and_then(Iterator::next);
                Entry {
                    key,
                    left: None,
                    right: Some(value),
                }
            }
            Ordering::Equal => {
                let (key, a) = self.a.take().expect("left merge entry");
                let (_, b) = self.b.take().expect("right merge entry");
                self.a = self.left.as_mut().and_then(Iterator::next);
                self.b = self.right.as_mut().and_then(Iterator::next);
                Entry {
                    key,
                    left: Some(a),
                    right: Some(b),
                }
            }
        };
        Ok(Some(result))
    }
    pub(super) fn count(&self, budget: &mut Budget) -> Result<usize, Diagnostic> {
        let mut cursor = self.clone();
        let mut count = 0;
        while cursor.next(budget)?.is_some() {
            count += 1;
        }
        Ok(count)
    }
}

#[derive(Clone)]
pub(super) struct Cells<'input> {
    left: Option<btree_set::Iter<'input, CellSite>>,
    right: Option<btree_set::Iter<'input, CellSite>>,
    a: Option<&'input CellSite>,
    b: Option<&'input CellSite>,
}
impl<'input> Cells<'input> {
    pub(super) fn new(
        left: Option<&'input BTreeSet<CellSite>>,
        right: Option<&'input BTreeSet<CellSite>>,
    ) -> Self {
        let mut left = left.map(BTreeSet::iter);
        let mut right = right.map(BTreeSet::iter);
        Self {
            a: left.as_mut().and_then(Iterator::next),
            b: right.as_mut().and_then(Iterator::next),
            left,
            right,
        }
    }
    pub(super) fn next(
        &mut self,
        budget: &mut Budget,
    ) -> Result<Option<&'input CellSite>, Diagnostic> {
        let order = match (self.a, self.b) {
            (None, None) => return Ok(None),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some(a), Some(b)) => equality::site_order(a, b, budget)?,
        };
        budget.tick(1)?;
        let result = if order == Ordering::Greater {
            self.b
        } else {
            self.a
        };
        if order != Ordering::Greater {
            self.a = self.left.as_mut().and_then(Iterator::next);
        }
        if order != Ordering::Less {
            self.b = self.right.as_mut().and_then(Iterator::next);
        }
        Ok(result)
    }
    pub(super) fn count(&self, budget: &mut Budget) -> Result<usize, Diagnostic> {
        let mut cursor = self.clone();
        let mut count = 0;
        while cursor.next(budget)?.is_some() {
            count += 1;
        }
        Ok(count)
    }
}

pub(super) trait Equal {
    fn equal(&self, other: &Self, budget: &mut Budget) -> Result<bool, Diagnostic>;
}
impl Equal for Value<'_, '_> {
    fn equal(&self, other: &Self, budget: &mut Budget) -> Result<bool, Diagnostic> {
        equality::value(self, other, budget)
    }
}
impl Equal for Closure<'_, '_> {
    fn equal(&self, other: &Self, budget: &mut Budget) -> Result<bool, Diagnostic> {
        equality::closure(self, other, budget)
    }
}
pub(super) struct Sequence<'input, T> {
    left: &'input [T],
    right: &'input [T],
    position: usize,
}
impl<T> Clone for Sequence<'_, T> {
    fn clone(&self) -> Self {
        Self {
            left: self.left,
            right: self.right,
            position: self.position,
        }
    }
}
impl<'input, T: Equal> Sequence<'input, T> {
    pub(super) fn new(left: &'input [T], right: &'input [T]) -> Self {
        Self {
            left,
            right,
            position: 0,
        }
    }
    pub(super) fn next(&mut self, budget: &mut Budget) -> Result<Option<&'input T>, Diagnostic> {
        if self.position < self.left.len() {
            let item = &self.left[self.position];
            self.position += 1;
            budget.tick(1)?;
            return Ok(Some(item));
        }
        while self.position - self.left.len() < self.right.len() {
            let index = self.position - self.left.len();
            self.position += 1;
            budget.tick(1)?;
            let item = &self.right[index];
            let mut duplicate = false;
            for earlier in self.left.iter().chain(&self.right[..index]) {
                if earlier.equal(item, budget)? {
                    duplicate = true;
                    break;
                }
            }
            if !duplicate {
                return Ok(Some(item));
            }
        }
        Ok(None)
    }
    pub(super) fn count(&self, budget: &mut Budget) -> Result<usize, Diagnostic> {
        let mut cursor = self.clone();
        let mut count = 0;
        while cursor.next(budget)?.is_some() {
            count += 1;
        }
        Ok(count)
    }
}
