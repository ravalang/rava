//! Final boundary inspection and declaration reports retain admitted descendants.
use super::super::transfer::FormalObligation;
use super::*;

pub(in crate::elaboration::task_ownership) struct Inspection<'a, 'm> {
    pub(in crate::elaboration::task_ownership) local: bool,
    pub(in crate::elaboration::task_ownership) dependencies: Vec<FormalGeneric<'a, 'm>>,
    pub(in crate::elaboration::task_ownership) callbacks: Vec<TaskFunction<'a, 'm>>,
    pub(in crate::elaboration::task_ownership) allocations: Vec<(Site, usize)>,
}
fn report_workspace() -> usize {
    size_of::<Inspection<'_, '_>>()
        + size_of::<FormalObligation<'_, '_>>()
        + size_of::<Vec<(&Value<'_, '_>, usize)>>()
        + size_of::<[(&Value<'_, '_>, usize); 2]>()
        + size_of::<FormalGeneric<'_, '_>>()
        + size_of::<[usize; 8]>()
}
impl shared::Session<'_> {
    pub(in crate::elaboration::task_ownership) fn inspect<'a, 'm>(
        &mut self,
        value: &Value<'a, 'm>,
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<Inspection<'a, 'm>>, Diagnostic> {
        self.run(retained, at, |budget| {
            budget.reserve(report_workspace())?;
            let mut output = Inspection {
                local: false,
                dependencies: Vec::new(),
                callbacks: budget.vector(3)?,
                allocations: budget.vector(4)?,
            };
            let mut pending = budget.vector(1)?;
            pending.push((value, 0));
            while let Some((value, depth)) = pending.pop() {
                budget.enter(depth)?;
                check_formals(&value.formals, budget)?;
                output.local |= value.local;
                for atom in &value.formals.encounter {
                    let mut present = false;
                    for old in &output.dependencies {
                        budget.tick(4)?;
                        if old == atom {
                            present = true;
                            break;
                        }
                    }
                    if !present {
                        grow(&mut output.dependencies, budget)?;
                        budget.tick(4)?;
                        output.dependencies.push(*atom);
                    }
                }
                for cell in &value.cells {
                    budget.tick(3)?;
                    if output.allocations.len() < 4 {
                        let next = (cell.allocation, cell.owner);
                        let mut found = false;
                        for old in &output.allocations {
                            budget.tick(5)?;
                            if *old == next {
                                found = true;
                                break;
                            }
                        }
                        if !found {
                            output.allocations.push(next);
                        }
                    }
                }
                for closure in &value.closures {
                    budget.tick(2)?;
                    if output.callbacks.len() < 3 {
                        let mut found = false;
                        for old in &output.callbacks {
                            budget.tick(2)?;
                            if *old == closure.function {
                                found = true;
                                break;
                            }
                        }
                        if !found {
                            output.callbacks.push(closure.function);
                        }
                    }
                }
                // Reverse push preserves field/item/capture encounter order. Generic
                // type actuals alone do not constitute a runtime capture.
                for closure in value.closures.iter().rev() {
                    for child in closure.captures.values().rev() {
                        grow(&mut pending, budget)?;
                        budget.tick(1)?;
                        pending.push((child, depth + 1));
                    }
                }
                for child in value.items.iter().rev() {
                    grow(&mut pending, budget)?;
                    budget.tick(1)?;
                    pending.push((child, depth + 1));
                }
                for child in value.fields.values().rev() {
                    grow(&mut pending, budget)?;
                    budget.tick(1)?;
                    pending.push((child, depth + 1));
                }
            }
            let bytes = pending.capacity() * size_of::<(&Value<'_, '_>, usize)>();
            drop(pending);
            budget.release(bytes);
            budget.release(report_workspace());
            Ok(output)
        })
    }
    pub(in crate::elaboration::task_ownership) fn copy_obligations<'a, 'm>(
        &mut self,
        input: &[FormalObligation<'a, 'm>],
        retained: usize,
        at: Span,
    ) -> Result<AdmittedTask<Vec<FormalObligation<'a, 'm>>>, Diagnostic> {
        self.run(retained, at, |budget| {
            budget.reserve(report_workspace())?;
            let mut output = budget.vector(input.len())?;
            for obligation in input {
                budget.tick(7)?;
                let mut dependencies = budget.vector(obligation.dependencies.len())?;
                for atom in &obligation.dependencies {
                    check_formal(*atom, budget)?;
                    dependencies.push(*atom);
                }
                output.push(FormalObligation {
                    key: obligation.key,
                    function: obligation.function,
                    source: obligation.source,
                    operation: obligation.operation,
                    reason: obligation.reason,
                    callback: obligation.callback,
                    dependencies,
                });
            }
            budget.release(report_workspace());
            Ok(output)
        })
    }
}
