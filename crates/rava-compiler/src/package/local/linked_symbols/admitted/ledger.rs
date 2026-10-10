//! Additional live storage and construction high-water stay separate.
use super::*;

pub(super) struct Ledger {
    pub(super) budget: LocalMetadataBudget,
    baseline: usize,
    peak: usize,
    pub(super) at: Option<Span>,
}
impl Ledger {
    pub(super) fn new(retained: usize, at: Option<Span>) -> Result<Self, Diagnostic> {
        Ok(Self {
            budget: LocalMetadataBudget::from_retained(retained, at)?,
            baseline: retained,
            peak: retained,
            at,
        })
    }
    pub(super) fn observe(&mut self) {
        self.peak = self.peak.max(self.budget.used());
    }
    pub(super) fn reserve(&mut self, bytes: usize) -> Result<(), Diagnostic> {
        self.budget.reserve(bytes, self.at)?;
        self.observe();
        Ok(())
    }
    pub(super) fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, Diagnostic> {
        let values = vector(count, &mut self.budget, self.at)?;
        self.observe();
        Ok(values)
    }
    pub(super) fn release(&mut self, bytes: usize) {
        self.observe();
        self.budget.release(bytes);
    }
    pub(super) fn retained(&self) -> usize {
        self.budget.used() - self.baseline
    }
    pub(super) fn peak(&self) -> usize {
        self.peak - self.baseline
    }
}
