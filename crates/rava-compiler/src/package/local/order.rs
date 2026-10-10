//! Canonical module initialization order over checked representative imports.
use super::{
    identity::{invalid, storage, vector},
    inputs::LocalMetadataBudget,
    linked_symbols::copy_owner,
    materialized::{CheckedSourceGraph, PhysicalSourceId},
};
use crate::package::{ModuleTable, diagnostics as d};
use rava_source::{
    Diagnostic, Span,
    diagnostic::{Explanation, FactValue, Reason},
    identity::ModuleIdentity,
};

struct Edge {
    from: usize,
    to: usize,
    span: Span,
}

struct Visit<'a> {
    modules: &'a ModuleTable,
    edges: &'a [Edge],
    states: Vec<u8>,
    chain: Vec<usize>,
    spans: Vec<Span>,
    order: Vec<ModuleIdentity>,
}
impl Visit<'_> {
    fn visit(&mut self, node: usize, budget: &mut LocalMetadataBudget) -> Result<(), Diagnostic> {
        if self.states[node] == 2 {
            return Ok(());
        }
        self.states[node] = 1;
        self.chain.push(node);
        let first = self.edges.partition_point(|edge| edge.from < node);
        let last = self.edges.partition_point(|edge| edge.from <= node);
        for index in first..last {
            let Edge { to, span, .. } = self.edges[index];
            if self.states[to] == 1 {
                let start = self
                    .chain
                    .iter()
                    .position(|&n| n == to)
                    .expect("active path");
                let nodes: Vec<_> = self.chain[start..]
                    .iter()
                    .copied()
                    .chain(std::iter::once(to))
                    .map(|i| self.modules.at(i).domain.clone())
                    .collect();
                let mut explanation = Explanation::new(Reason::ImportCycle);
                explanation.fact(
                    FactValue::Cycle {
                        kind: "module imports".into(),
                        nodes: nodes.clone(),
                    },
                    Some(span),
                );
                d::requirement(
                    &mut explanation,
                    "R066",
                    "Module dependencies must have an acyclic initialization order.",
                    Some(span),
                );
                let mut error = d::finish(
                    "E_MODULE_CYCLE",
                    "R066",
                    format!(
                        "These imports lead back to `{}`: {}.",
                        self.modules.at(to).domain,
                        nodes.join(" → ")
                    ),
                    Some(span),
                    explanation,
                    "Move the shared declarations into a module both sides can import, or remove the dependency that closes this cycle.",
                );
                for &at in self.spans[start..].iter().take(8) {
                    d::related(&mut error, at, "This import is part of the cycle.");
                }
                return Err(error);
            }
            self.spans.push(span);
            self.visit(to, budget)?;
            self.spans.pop();
        }
        self.chain.pop();
        self.states[node] = 2;
        self.order
            .push(copy_owner(self.modules.at(node).owner(), budget, None)?);
        Ok(())
    }
}

pub(super) fn module_order(
    graph: &CheckedSourceGraph,
    modules: &ModuleTable,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<Vec<ModuleIdentity>, Diagnostic> {
    let mut edges = vector::<Edge>(graph.imports().len(), budget, at)?;
    for import in graph.imports() {
        let from = modules.index_of(import.source()).ok_or_else(|| {
            invalid(
                "The import source must belong to the checked module inventory.",
                Some(import.span()),
            )
        })?;
        if PhysicalSourceId::of(&modules.at(from).source) != import.physical_source() {
            continue;
        }
        let to = modules.index_of(import.target()).ok_or_else(|| {
            invalid(
                "The import target must belong to the checked module inventory.",
                Some(import.span()),
            )
        })?;
        edges.push(Edge {
            from,
            to,
            span: import.span(),
        });
    }
    edges.sort_unstable_by_key(|e| (e.from, e.to, e.span.range().start));
    let mut states = vector(modules.len(), budget, at)?;
    states.resize(modules.len(), 0);
    let mut visit = Visit {
        modules,
        edges: &edges,
        states,
        chain: vector(modules.len(), budget, at)?,
        spans: vector(modules.len(), budget, at)?,
        order: vector(modules.len(), budget, at)?,
    };
    for node in 0..modules.len() {
        visit.visit(node, budget)?;
    }
    let released = storage::<Edge>(edges.capacity())
        + storage::<u8>(visit.states.capacity())
        + storage::<usize>(visit.chain.capacity())
        + storage::<Span>(visit.spans.capacity());
    let order = visit.order;
    drop(visit.states);
    drop(visit.chain);
    drop(visit.spans);
    drop(edges);
    budget.release(released);
    Ok(order)
}
