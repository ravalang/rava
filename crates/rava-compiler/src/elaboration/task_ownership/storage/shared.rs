//! Storage operations charged to one analysis-wide work counter.
use super::*;

pub(in crate::elaboration::task_ownership) struct Session<'work> {
    pub(in crate::elaboration::task_ownership) work: &'work mut usize,
    pub(in crate::elaboration::task_ownership) peak: &'work mut usize,
}
impl Session<'_> {
    pub(in crate::elaboration::task_ownership) fn build_value<'a, 'm>(
        &mut self,
        retained: usize,
        at: Span,
        operation: impl for<'build> FnOnce(
            &mut building::ValueBuilder<'build, 'a, 'm>,
        ) -> Result<(), Diagnostic>,
    ) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
        self.run(retained, at, |budget| building::value(budget, operation))
    }
    pub(in crate::elaboration::task_ownership) fn build_generic_facts<'a, 'm>(
        &mut self,
        retained: usize,
        at: Span,
        operation: impl for<'build> FnOnce(
            &mut building::ValueBuilder<'build, 'a, 'm>,
        ) -> Result<(), Diagnostic>,
    ) -> Result<AdmittedTask<GenericFacts<'a, 'm>>, Diagnostic> {
        self.run(retained, at, |budget| {
            building::generic_facts(budget, operation)
        })
    }
    pub(super) fn run<T>(
        &mut self,
        retained: usize,
        at: Span,
        operation: impl FnOnce(&mut Budget) -> Result<T, Diagnostic>,
    ) -> Result<AdmittedTask<T>, Diagnostic> {
        let mut budget = Budget::new::<T>(retained, at)?;
        let before = *self.work;
        budget.work = before;
        let result = budget.tick(0).and_then(|()| operation(&mut budget));
        *self.work = budget.work;
        *self.peak = (*self.peak).max(retained.saturating_add(budget.peak));
        budget.work -= before;
        result.map(|value| budget.finish(value))
    }
    pub(in crate::elaboration::task_ownership) fn copy_value<'a, 'm>(
        &mut self,
        input: &Value<'a, 'm>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
        self.run(retained, at, |budget| super::copy_value(input, budget))
    }
    #[cfg(test)]
    pub(in crate::elaboration::task_ownership) fn formal<'a, 'm>(
        &mut self,
        function: TaskFunction<'a, 'm>,
        ordinal: usize,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
        self.run(retained, at, |budget| {
            build_formal_value(function, ordinal, budget)
        })
    }
    pub(in crate::elaboration::task_ownership) fn copy_generic_facts<'a, 'm>(
        &mut self,
        input: &GenericFacts<'a, 'm>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<GenericFacts<'a, 'm>>, Diagnostic> {
        self.run(retained, at, |budget| {
            build_generic_facts(input, None, budget)
        })
    }
    pub(in crate::elaboration::task_ownership) fn join_generic_facts<'a, 'm>(
        &mut self,
        left: &GenericFacts<'a, 'm>,
        right: &GenericFacts<'a, 'm>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<GenericFacts<'a, 'm>>, Diagnostic> {
        self.run(retained, at, |budget| {
            build_generic_facts(left, Some(right), budget)
        })
    }
    pub(in crate::elaboration::task_ownership) fn equal_generic_facts(
        &mut self,
        left: &GenericFacts<'_, '_>,
        right: &GenericFacts<'_, '_>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<bool>, Diagnostic> {
        self.run(retained, at, |budget| {
            equality::generic_facts(left, right, budget)
        })
    }
    pub(in crate::elaboration::task_ownership) fn exact_generic_facts(
        &mut self,
        left: &GenericFacts<'_, '_>,
        right: &GenericFacts<'_, '_>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<bool>, Diagnostic> {
        self.run(retained, at, |budget| {
            equality::exact_generic_facts(left, right, budget)
        })
    }
    pub(in crate::elaboration::task_ownership) fn join_value<'a, 'm>(
        &mut self,
        left: &Value<'a, 'm>,
        right: &Value<'a, 'm>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
        self.run(retained, at, |budget| {
            build_value(Input::Join(Some(left), right), budget)
        })
    }
    pub(in crate::elaboration::task_ownership) fn equal_value(
        &mut self,
        left: &Value<'_, '_>,
        right: &Value<'_, '_>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<bool>, Diagnostic> {
        self.run(retained, at, |budget| equality::value(left, right, budget))
    }
    pub(in crate::elaboration::task_ownership) fn exact_value(
        &mut self,
        left: &Value<'_, '_>,
        right: &Value<'_, '_>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<bool>, Diagnostic> {
        self.run(retained, at, |budget| {
            equality::exact_value(left, right, budget)
        })
    }
    pub(in crate::elaboration::task_ownership) fn join_environment<'a, 'm>(
        &mut self,
        left: &Environment<'a, 'm>,
        right: &Environment<'a, 'm>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<Environment<'a, 'm>>, Diagnostic> {
        self.run(retained, at, |budget| {
            build_environment(left, right, budget)
        })
    }
    pub(in crate::elaboration::task_ownership) fn equal_environment(
        &mut self,
        left: &Environment<'_, '_>,
        right: &Environment<'_, '_>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<bool>, Diagnostic> {
        self.run(retained, at, |budget| {
            equality::environment(left, right, budget)
        })
    }
    pub(in crate::elaboration::task_ownership) fn exact_environment(
        &mut self,
        left: &Environment<'_, '_>,
        right: &Environment<'_, '_>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<bool>, Diagnostic> {
        self.run(retained, at, |budget| {
            equality::exact_environment(left, right, budget)
        })
    }
    pub(in crate::elaboration::task_ownership) fn join_store<'a, 'm>(
        &mut self,
        left: &CellStore<'a, 'm>,
        right: &CellStore<'a, 'm>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<CellStore<'a, 'm>>, Diagnostic> {
        self.run(retained, at, |budget| build_store(left, right, budget))
    }
    pub(in crate::elaboration::task_ownership) fn equal_store(
        &mut self,
        left: &CellStore<'_, '_>,
        right: &CellStore<'_, '_>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<bool>, Diagnostic> {
        self.run(retained, at, |budget| equality::store(left, right, budget))
    }
    pub(in crate::elaboration::task_ownership) fn exact_store(
        &mut self,
        left: &CellStore<'_, '_>,
        right: &CellStore<'_, '_>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<bool>, Diagnostic> {
        self.run(retained, at, |budget| {
            equality::exact_store(left, right, budget)
        })
    }
}
