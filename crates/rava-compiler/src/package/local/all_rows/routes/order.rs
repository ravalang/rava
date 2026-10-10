use super::*;
use crate::package::diagnostics as d;
use rava_source::diagnostic::{Explanation, FactValue, Reason};
struct Frame {
    source: usize,
    next: usize,
    incoming: Option<Span>,
}
pub(super) fn build(
    plan: &RowPlan<'_, '_>,
    imports: &[RowImport<'_>],
    ranges: &[Range<usize>],
    result: &mut Vec<usize>,
    budget: &mut LocalMetadataBudget,
) -> Result<usize, Diagnostic> {
    let before = budget.used();
    let source = plan.sources()[0].source;
    budget.reserve(
        size_of::<Vec<usize>>() + size_of::<Vec<u8>>() + size_of::<Vec<Frame>>(),
        source.span(0..0).ok(),
    )?;
    let mut edges = vector(imports.len(), budget, source)?;
    edges.extend(0..imports.len());
    edges.sort_unstable_by(|&a, &b| {
        imports[a]
            .source
            .cmp(&imports[b].source)
            .then_with(|| imports[a].original.domain.cmp(&imports[b].original.domain))
            .then_with(|| imports[a].original.alias.cmp(&imports[b].original.alias))
    });
    let mut state = vector::<u8>(plan.sources().len(), budget, source)?;
    state.resize(plan.sources().len(), 0);
    let mut stack = vector::<Frame>(plan.sources().len(), budget, source)?;
    for root in 0..plan.sources().len() {
        if state[root] == 2 {
            continue;
        }
        state[root] = 1;
        stack.push(Frame {
            source: root,
            next: ranges[root].start,
            incoming: None,
        });
        while let Some(frame) = stack.last_mut() {
            let current = frame.source;
            if frame.next == ranges[current].end {
                stack.pop();
                state[current] = 2;
                result.push(current);
                continue;
            }
            let edge = &imports[edges[frame.next]];
            frame.next += 1;
            let RowTarget::Own { source: next } = &edge.target else {
                continue;
            };
            let next = *next;
            match state[next] {
                2 => continue,
                1 => return Err(cycle(plan, &stack, edge, next)),
                _ => {}
            }
            state[next] = 1;
            stack.push(Frame {
                source: next,
                next: ranges[next].start,
                incoming: Some(edge.original.domain_span),
            });
        }
    }
    let peak = budget.used();
    drop(stack);
    drop(state);
    drop(edges);
    budget.release(peak - before);
    Ok(peak)
}
fn cycle(plan: &RowPlan<'_, '_>, stack: &[Frame], edge: &RowImport<'_>, next: usize) -> Diagnostic {
    let start = stack
        .iter()
        .position(|frame| frame.source == next)
        .expect("active source");
    let nodes = stack[start..]
        .iter()
        .map(|frame| bind::domain(plan.sources()[frame.source].owner).to_owned())
        .chain(std::iter::once(edge.original.domain.clone()))
        .collect::<Vec<_>>();
    let at = edge.original.domain_span;
    let message = format!(
        "These imports lead back to `{}`: {}.",
        edge.original.domain,
        nodes.join(" → ")
    );
    let mut explanation = Explanation::new(Reason::ImportCycle);
    explanation.fact(
        FactValue::Cycle {
            kind: "module imports".into(),
            nodes,
        },
        Some(at),
    );
    d::requirement(
        &mut explanation,
        "R066",
        "Module dependencies must have an acyclic initialization order.",
        Some(at),
    );
    let mut error = d::finish(
        "E_MODULE_CYCLE",
        "R066",
        message,
        Some(at),
        explanation,
        "Move the shared declarations into a module both sides can import, or remove the dependency that closes this cycle.",
    );
    for at in stack[start + 1..]
        .iter()
        .filter_map(|frame| frame.incoming)
        .take(8)
    {
        d::related(&mut error, at, "This import is part of the cycle.");
    }
    error
}
