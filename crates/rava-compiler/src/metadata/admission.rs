//! Shared live storage admission for checked metadata copies.
use crate::package::interface::admission::Budget;
use rava_source::Diagnostic;
use std::{cell::RefCell, mem::size_of};

pub(crate) trait Allocation {
    fn reserve(&self, bytes: usize) -> Result<(), Diagnostic>;
    fn release(&self, bytes: usize);
    fn remaining(&self) -> usize;
    fn failure(&self) -> Diagnostic;
}
impl Allocation for RefCell<&mut Budget> {
    fn reserve(&self, bytes: usize) -> Result<(), Diagnostic> {
        self.borrow_mut().reserve(bytes)
    }
    fn release(&self, bytes: usize) {
        self.borrow_mut().release(bytes);
    }
    fn remaining(&self) -> usize {
        self.borrow().remaining()
    }
    fn failure(&self) -> Diagnostic {
        let budget = self.borrow();
        budget.failure(
            budget
                .used()
                .saturating_add(budget.remaining())
                .saturating_add(1),
        )
    }
}
pub(crate) type Alloc<'a> = Option<&'a dyn Allocation>;
pub(crate) fn reserve(budget: Alloc<'_>, bytes: usize) -> Result<(), Diagnostic> {
    if let Some(budget) = budget {
        budget.reserve(bytes)?;
    }
    Ok(())
}
pub(crate) fn text(budget: Alloc<'_>, value: &str) -> Result<String, Diagnostic> {
    reserve(budget, value.len())?;
    let mut result = String::new();
    if let Some(budget) = budget {
        result
            .try_reserve_exact(value.len())
            .map_err(|_| budget.failure())?;
        budget.reserve(result.capacity().saturating_sub(value.len()))?;
    }
    result.push_str(value);
    Ok(result)
}
pub(crate) fn vector<T>(budget: Alloc<'_>, count: usize) -> Result<Vec<T>, Diagnostic> {
    reserve(budget, count.saturating_mul(size_of::<T>()))?;
    let mut result = Vec::new();
    if let Some(budget) = budget {
        result
            .try_reserve_exact(count)
            .map_err(|_| budget.failure())?;
        budget.reserve(
            result
                .capacity()
                .saturating_sub(count)
                .saturating_mul(size_of::<T>()),
        )?;
    } else {
        result.reserve_exact(count);
    }
    Ok(result)
}
pub(crate) fn collect<T>(
    budget: Alloc<'_>,
    count: usize,
    values: impl IntoIterator<Item = Result<T, Diagnostic>>,
) -> Result<Vec<T>, Diagnostic> {
    let mut result = vector(budget, count)?;
    for value in values {
        push(budget, &mut result, value?)?;
    }
    Ok(result)
}
pub(crate) fn push<T>(budget: Alloc<'_>, values: &mut Vec<T>, value: T) -> Result<(), Diagnostic> {
    if values.len() == values.capacity() {
        let old = values.capacity();
        let next = old.saturating_mul(2).max(4);
        reserve(budget, next.saturating_mul(size_of::<T>()))?;
        if let Some(budget) = budget {
            values
                .try_reserve_exact(next - values.len())
                .map_err(|_| budget.failure())?;
            budget.reserve(
                values
                    .capacity()
                    .saturating_sub(next)
                    .saturating_mul(size_of::<T>()),
            )?;
            budget.release(old.saturating_mul(size_of::<T>()));
        } else {
            values.reserve_exact(next - values.len());
        }
    }
    values.push(value);
    Ok(())
}
pub(crate) fn boxed<T>(budget: Alloc<'_>, value: T) -> Result<Box<T>, Diagnostic> {
    reserve(budget, size_of::<T>())?;
    Ok(Box::new(value))
}
/// The containing owner retains the inline root; this copy admits its typed heap.
pub(crate) fn copy<T: super::TypedMetadata>(budget: Alloc<'_>, value: &T) -> Result<T, Diagnostic> {
    let Some(budget) = budget else {
        return Ok(value.clone());
    };
    super::copy_typed_metadata(
        value,
        &mut |bytes| budget.reserve(bytes),
        &mut |bytes| budget.release(bytes),
        &|| budget.failure(),
    )
}
/// Temporary map/index storage is released at the end of its lexical scope.
pub(crate) struct Scratch<'a> {
    budget: Alloc<'a>,
    bytes: usize,
}
impl<'a> Scratch<'a> {
    pub(crate) fn retain(mut self) {
        self.bytes = 0;
    }
    pub(crate) fn grow(&mut self, bytes: usize) -> Result<(), Diagnostic> {
        reserve(self.budget, bytes)?;
        self.bytes = self.bytes.saturating_add(bytes);
        Ok(())
    }
    pub(crate) fn new(budget: Alloc<'a>, bytes: usize) -> Result<Self, Diagnostic> {
        reserve(budget, bytes)?;
        Ok(Self { budget, bytes })
    }
}
impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        if let Some(budget) = self.budget {
            budget.release(self.bytes);
        }
    }
}
