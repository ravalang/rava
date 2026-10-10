//! Prebuilt example replacements retain the complete original diagnostic.
use super::*;
use crate::test_sources::example::{ExampleProjection, OriginalSpans};
use std::ops::Range;

const CONTEXT: &str = "This diagnostic belongs to the extracted documentation example.";
struct Name {
    fact: usize,
    value: String,
}
const WORKSPACE: usize = size_of::<Budget>()
    + size_of::<Vec<Label>>()
    + size_of::<Vec<Span>>()
    + size_of::<Vec<Name>>()
    + size_of::<OriginalSpans<'static>>() * 2
    + size_of::<std::slice::Iter<'static, Label>>()
    + size_of::<std::slice::Iter<'static, Fact>>()
    + size_of::<std::vec::IntoIter<Name>>()
    + size_of::<Name>()
    + size_of::<Label>()
    + 3 * size_of::<String>()
    + size_of::<ExampleProjection<'static>>()
    + 24 * size_of::<usize>();

fn text(value: &str, budget: &mut Budget) -> Result<String, AdmittedWireError> {
    budget.reserve(value.len())?;
    let mut result = String::new();
    result
        .try_reserve_exact(value.len())
        .map_err(|_| WireError::Allocation)?;
    budget.reserve(result.capacity() - value.len())?;
    result.push_str(value);
    Ok(result)
}
fn labels_storage(labels: &Vec<Label>) -> usize {
    labels.capacity() * size_of::<Label>()
        + labels
            .iter()
            .map(|label| label.message.capacity())
            .sum::<usize>()
}
fn proposal_storage(proposal: &Proposal) -> usize {
    let Proposal {
        kind: _,
        preferred: _,
        needs_ownership_check: _,
        message,
        preview,
        preview_changes,
        assumption,
        edits,
        evidence,
        validation: _,
    } = proposal;
    message.capacity()
        + preview.capacity()
        + preview_changes.capacity() * size_of::<Range<usize>>()
        + assumption.as_ref().map_or(0, String::capacity)
        + edits.capacity() * size_of::<SourceEdit>()
        + edits
            .iter()
            .map(
                |SourceEdit {
                     span: _,
                     replacement,
                 }| replacement.capacity(),
            )
            .sum::<usize>()
        + evidence.capacity() * size_of::<usize>()
}
fn one(mut spans: OriginalSpans<'_>) -> Option<Span> {
    let first = spans.next()?;
    spans.next().is_none().then_some(first)
}
impl AdmittedDiagnostic {
    /// The allowance includes this owner; all other caller owners stay retained.
    /// Allocation failure preserves the diagnostic. Success replaces its receipt
    /// and reports this projection phase's peak, including the original owner.
    pub fn project_example(
        &mut self,
        projection: &ExampleProjection<'_>,
        sources: &SourceMap,
        allowance_including_self: usize,
    ) -> Result<(), AdmittedWireError> {
        let mut budget = Budget::for_projection(allowance_including_self);
        budget.reserve(self.metadata_bytes)?;
        budget.reserve(WORKSPACE)?;
        projection.admit(sources)?;
        let mut label_count = 0usize;
        let mut needs_context = false;
        for label in &self.diagnostic.labels {
            let count = projection
                .spans(sources, label.span)
                .map_or(0, Iterator::count);
            label_count = label_count.saturating_add(count);
            needs_context |= count == 0;
        }
        needs_context |= label_count == 0;
        let mut labels =
            budget.vector::<Label>(label_count.saturating_add(usize::from(needs_context)))?;
        for label in &self.diagnostic.labels {
            if let Some(spans) = projection.spans(sources, label.span) {
                for span in spans {
                    labels.push(Label {
                        span,
                        message: text(&label.message, &mut budget)?,
                        primary: label.primary,
                    });
                }
            }
        }
        if needs_context {
            labels.push(Label {
                span: projection.origin(),
                message: text(CONTEXT, &mut budget)?,
                primary: labels.is_empty(),
            });
        }
        let mut validation = Vec::new();
        let mut names = Vec::new();
        if let Some(explanation) = &self.diagnostic.explanation {
            let count = explanation
                .validation_sources
                .iter()
                .fold(0usize, |count, at| {
                    count.saturating_add(projection.spans(sources, *at).map_or(0, Iterator::count))
                });
            validation = budget.vector::<Span>(count)?;
            for at in &explanation.validation_sources {
                if let Some(spans) = projection.spans(sources, *at) {
                    validation.extend(spans);
                }
            }
            let count = explanation
                .facts
                .iter()
                .filter(|fact| {
                    fact.origin.is_some_and(|at| projection.is_generated(at))
                        && matches!(fact.value, FactValue::Source { .. })
                })
                .count();
            names = budget.vector::<Name>(count)?;
            for (index, fact) in explanation.facts.iter().enumerate() {
                if fact.origin.is_some_and(|at| projection.is_generated(at))
                    && matches!(fact.value, FactValue::Source { .. })
                {
                    names.push(Name {
                        fact: index,
                        value: text(projection.original().name(), &mut budget)?,
                    });
                }
            }
        }
        // All replacements are now owned and admitted. The mutation below only
        // moves allocations or drops old owners; every fallible step precedes it.
        let old = std::mem::replace(&mut self.diagnostic.labels, labels);
        let released = labels_storage(&old);
        drop(old);
        budget.release(released);
        let names_backing = names.capacity() * size_of::<Name>();
        if let Some(explanation) = &mut self.diagnostic.explanation {
            for fact in &mut explanation.facts {
                fact.origin = fact
                    .origin
                    .and_then(|at| projection.spans(sources, at).and_then(one));
            }
            for Name { fact, value } in names {
                let fact = &mut explanation.facts[fact];
                let FactValue::Source {
                    name,
                    byte_offset,
                    byte_length,
                } = &mut fact.value
                else {
                    unreachable!("prebuilt source fact name")
                };
                let old = std::mem::replace(name, value);
                let released = old.capacity();
                drop(old);
                budget.release(released);
                *byte_offset = fact.origin.map(|span| span.range().start);
                *byte_length = fact.origin.map(|span| span.range().len());
            }
            let old = std::mem::replace(&mut explanation.validation_sources, validation);
            let released = old.capacity() * size_of::<Span>();
            drop(old);
            budget.release(released);
            if !explanation.proposals.is_empty() {
                let released = explanation.proposals.iter().map(proposal_storage).sum();
                explanation.proposals.clear();
                budget.release(released);
                explanation.assistance_truncated = true;
            }
        } else {
            drop(names);
            drop(validation);
        }
        budget.release(names_backing);
        budget.release(WORKSPACE);
        self.metadata_bytes = budget.used();
        self.peak_metadata_bytes = budget.peak();
        Ok(())
    }
}
