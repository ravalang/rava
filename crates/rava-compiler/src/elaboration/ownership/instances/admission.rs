use super::*;
use crate::{
    metadata::admission::Allocation,
    package::interface::admission::{Budget, MAXIMUM},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub(in crate::elaboration::ownership) struct Ledger {
    pub(in crate::elaboration::ownership) budget: Rc<RefCell<Budget>>,
    work: Cell<usize>,
    maximum_work: usize,
    baseline: usize,
}
impl Ledger {
    pub(in crate::elaboration::ownership) fn new(
        baseline: usize,
        at: Span,
    ) -> Result<Self, Diagnostic> {
        Self::with_limits(baseline, at, MAXIMUM, MAX_INFERENCE_WORK)
    }
    pub(in crate::elaboration::ownership) fn with_limits(
        baseline: usize,
        at: Span,
        bytes: usize,
        work: usize,
    ) -> Result<Self, Diagnostic> {
        let mut budget = Budget::package(bytes, at, "affine instance metadata bytes");
        budget.reserve(baseline)?;
        budget
            .reserve(size_of::<Self>() + size_of::<RefCell<Budget>>() + 2 * size_of::<usize>())?;
        Ok(Self {
            budget: Rc::new(RefCell::new(budget)),
            work: Cell::new(0),
            maximum_work: work,
            baseline,
        })
    }
    pub(in crate::elaboration::ownership) fn step(
        &self,
        count: usize,
        at: Span,
    ) -> Result<(), Diagnostic> {
        let observed = self.work.get().saturating_add(count);
        self.work.set(observed);
        if observed > self.maximum_work {
            return Err(type_diagnostics::limit(
                "affine instance steps",
                self.maximum_work,
                observed,
                "R052",
                at,
            ));
        }
        Ok(())
    }
    #[cfg(test)]
    pub(in crate::elaboration::ownership) fn work(&self) -> usize {
        self.work.get()
    }
    pub(in crate::elaboration::ownership) fn used(&self) -> usize {
        self.budget.borrow().used()
    }
    pub(in crate::elaboration::ownership) fn peak(&self) -> usize {
        self.budget.borrow().peak().saturating_sub(self.baseline)
    }
    pub(in crate::elaboration::ownership) fn ticket(
        &self,
        bytes: usize,
    ) -> Result<Receipt, Diagnostic> {
        self.reserve(bytes)?;
        Ok(Receipt {
            budget: self.budget.clone(),
            bytes,
        })
    }
    pub(in crate::elaboration::ownership) fn retained_since(&self, before: usize) -> Receipt {
        Receipt {
            budget: self.budget.clone(),
            bytes: self.used().saturating_sub(before),
        }
    }
    pub(in crate::elaboration::ownership) fn text(
        &self,
        text: &str,
        at: Span,
    ) -> Result<(String, Receipt), Diagnostic> {
        self.step(text.len().saturating_add(2), at)?;
        let before = self.used();
        let value = crate::metadata::admission::text(Some(self), text)?;
        Ok((value, self.retained_since(before)))
    }
    pub(in crate::elaboration::ownership) fn vector<T>(
        &self,
        count: usize,
    ) -> Result<(Vec<T>, Receipt), Diagnostic> {
        let before = self.used();
        let value = crate::metadata::admission::vector(Some(self), count)?;
        Ok((value, self.retained_since(before)))
    }
    pub(in crate::elaboration::ownership) fn text_equal(
        &self,
        a: &str,
        b: &str,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        self.step(3, at)?;
        if a.len() != b.len() {
            return Ok(false);
        }
        for (a, b) in a.as_bytes().iter().zip(b.as_bytes()) {
            self.step(3, at)?;
            if a != b {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
impl Allocation for Ledger {
    fn reserve(&self, bytes: usize) -> Result<(), Diagnostic> {
        self.budget.borrow_mut().reserve(bytes)
    }
    fn release(&self, bytes: usize) {
        self.budget.borrow_mut().release(bytes);
    }
    fn remaining(&self) -> usize {
        self.budget.borrow().remaining()
    }
    fn failure(&self) -> Diagnostic {
        self.budget.borrow().failure(
            self.used()
                .saturating_add(self.remaining())
                .saturating_add(1),
        )
    }
}
pub(in crate::elaboration::ownership) struct Receipt {
    budget: Rc<RefCell<Budget>>,
    bytes: usize,
}
impl Receipt {
    pub(in crate::elaboration::ownership) fn grow(
        &mut self,
        bytes: usize,
    ) -> Result<(), Diagnostic> {
        self.budget.borrow_mut().reserve(bytes)?;
        self.bytes = self.bytes.saturating_add(bytes);
        Ok(())
    }
    pub(in crate::elaboration::ownership) fn absorb(&mut self, mut other: Self) {
        assert!(Rc::ptr_eq(&self.budget, &other.budget));
        self.bytes = self.bytes.saturating_add(other.bytes);
        other.bytes = 0;
    }
}
impl std::fmt::Debug for Receipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Receipt").field(&self.bytes).finish()
    }
}
impl Drop for Receipt {
    fn drop(&mut self) {
        self.budget.borrow_mut().release(self.bytes);
    }
}
pub(in crate::elaboration::ownership) fn tree<K, V>(count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    (1 + count.saturating_sub(1) / 5).saturating_mul(
        13 * size_of::<usize>()
            + 4
            + 11 * (size_of::<K>() + size_of::<V>())
            + 6 * size_of::<usize>(),
    )
}
