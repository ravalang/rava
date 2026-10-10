//! Heap control, scalar moves and fallible comparisons share one cursor.
use super::*;

pub(super) fn sort<T, C: FnMut(usize) -> Result<(), Diagnostic>>(
    values: &mut [T],
    charge: &mut C,
    mut compare: impl FnMut(&T, &T, &mut C) -> Result<Ordering, Diagnostic>,
) -> Result<(), Diagnostic> {
    fn sift<T, C: FnMut(usize) -> Result<(), Diagnostic>>(
        values: &mut [T],
        mut root: usize,
        end: usize,
        charge: &mut C,
        compare: &mut impl FnMut(&T, &T, &mut C) -> Result<Ordering, Diagnostic>,
    ) -> Result<(), Diagnostic> {
        loop {
            charge(6)?;
            let left = root.saturating_mul(2).saturating_add(1);
            if left >= end {
                return Ok(());
            }
            let right = left + 1;
            let child = if right < end {
                charge(2)?;
                if compare(&values[left], &values[right], charge)? == Ordering::Less {
                    right
                } else {
                    left
                }
            } else {
                left
            };
            charge(2)?;
            if compare(&values[root], &values[child], charge)? != Ordering::Less {
                return Ok(());
            }
            charge(3)?;
            values.swap(root, child);
            root = child;
        }
    }
    charge(2)?;
    for root in (0..values.len() / 2).rev() {
        charge(2)?;
        sift(values, root, values.len(), charge, &mut compare)?;
    }
    for end in (1..values.len()).rev() {
        charge(3)?;
        values.swap(0, end);
        sift(values, 0, end, charge, &mut compare)?;
    }
    Ok(())
}
