//! Finite capability graphs retain selected edges through structural recursion.
use super::*;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct StoredSafety {
    pub impossible: bool,
    pub rigids: BTreeSet<usize>,
}
struct Edge {
    target: usize,
    selected: Option<Span>,
}
struct Node {
    ty: Ty,
    capability: Requirement,
    edges: Vec<Edge>,
    supported: bool,
    parent: Option<(usize, String, Option<Span>)>,
    depth: usize,
}
type Member = (String, Ty, Option<Span>);
type CapabilityChild = (Ty, Requirement, Option<Span>, String, Option<Span>);

fn charge(work: &mut usize, span: Span) -> Result<(), Diagnostic> {
    *work = work.saturating_add(1);
    if *work > MAX_INFERENCE_WORK {
        return Err(type_diagnostics::limit(
            "comparison proof work",
            MAX_INFERENCE_WORK,
            *work,
            "R015",
            span,
        ));
    }
    Ok(())
}
fn comparable_opaque(name: &str) -> bool {
    matches!(
        name,
        "Duration"
            | "Instant"
            | "Bytes"
            | "RelativePath"
            | "CivilTime"
            | "Html"
            | "Markdown"
            | "Ui"
            | "SafeUrl"
    )
}

impl Checker<'_> {
    fn representation_members(
        &self,
        ty: &Ty,
        span: Span,
    ) -> Result<Option<Vec<Member>>, Diagnostic> {
        let Ty::Named(name, args) = ty else {
            return Ok(None);
        };
        if matches!(
            name.as_str(),
            "List" | "Option" | "Outcome" | "Pair" | "Set" | "Dictionary"
        ) {
            return Ok(Some(
                args.iter()
                    .enumerate()
                    .map(|(index, arg)| {
                        let role = match (name.as_str(), index) {
                            ("List" | "Set", _) => "element",
                            ("Option", _) => "present value",
                            ("Outcome", 0) => "perfect value",
                            ("Outcome", _) => "imperfect reason",
                            ("Dictionary", 0) => "key",
                            ("Dictionary", _) => "value",
                            ("Pair", 0) => "first value",
                            _ => "second value",
                        };
                        (role.into(), arg.clone(), None)
                    })
                    .collect(),
            ));
        }
        if self
            .checked_concept(name)
            .is_some_and(|concept| matches!(concept.members, CheckedMembers::Record(_)))
            || matches!(self.declarations.get(name), Some(Declaration::Record(_)))
            || resources::fields(name, args, false).is_some()
            || narrative::builtin_fields(name, args).is_some()
        {
            return self.fields(ty, span).map(|fields| {
                Some(
                    fields
                        .into_iter()
                        .map(|(name, ty, at)| (format!("field `{name}`"), ty, Some(at)))
                        .collect(),
                )
            });
        }
        if self
            .checked_concept(name)
            .is_some_and(|concept| matches!(concept.members, CheckedMembers::Variant(_)))
            || matches!(self.declarations.get(name), Some(Declaration::Variant(_)))
            || resources::cases(name, args).is_some()
            || tree::cases(name).is_some()
            || matches!(
                name.as_str(),
                "ArithmeticIssue" | "AssessmentIssue" | "RangeIssue"
            )
        {
            return self.cases(ty, span).map(|cases| {
                Some(
                    cases
                        .into_iter()
                        .filter_map(|(name, ty)| {
                            ty.map(|ty| (format!("payload of `{name}`"), ty, None))
                        })
                        .collect(),
                )
            });
        }
        Ok(None)
    }

    pub(super) fn derive_stored_safety(
        &self,
        ty: &Ty,
        span: Span,
        work: &mut usize,
    ) -> Result<StoredSafety, Diagnostic> {
        let mut result = StoredSafety::default();
        for (_, member, _) in self.representation_members(ty, span)?.unwrap_or_default() {
            charge(work, span)?;
            let member = self.stored_safety_bounded(&member, span, work)?;
            result.impossible |= member.impossible;
            result.rigids.extend(member.rigids);
        }
        Ok(result)
    }

    fn stored_safety_bounded(
        &self,
        ty: &Ty,
        span: Span,
        work: &mut usize,
    ) -> Result<StoredSafety, Diagnostic> {
        let mut result = StoredSafety::default();
        let mut pending = VecDeque::from([(ty.clone(), 0)]);
        let mut seen = BTreeSet::new();
        // Nominal summaries are recomputed from all stored members to a fixed
        // point before use. Substitute only their demanded generic arguments.
        while let Some((ty, depth)) = pending.pop_front() {
            charge(work, span)?;
            let ty = self.solver.resolve_checked(&ty, span)?;
            if !seen.insert(ty.clone()) {
                continue;
            }
            if depth >= MAX_TYPE_DEPTH {
                return Err(type_diagnostics::limit(
                    "comparison safety type depth",
                    MAX_TYPE_DEPTH,
                    depth,
                    "R015",
                    span,
                ));
            }
            if seen.len() > MAX_MATERIALIZED_TYPE_NODES {
                return Err(type_diagnostics::limit(
                    "comparison safety type expansion",
                    MAX_MATERIALIZED_TYPE_NODES,
                    seen.len(),
                    "R015",
                    span,
                ));
            }
            match &ty {
                Ty::Var(_) => {
                    self.solver.determined(&ty, span)?;
                    result.impossible = true;
                }
                Ty::Rigid { id, .. } => {
                    result.rigids.insert(*id);
                }
                Ty::Function(..) | Ty::Never => result.impossible = true,
                Ty::Named(name, args) if self.concepts.contains_key(name) => {
                    let summary = &self.concepts[name].comparison_safe;
                    result.impossible |= summary.impossible;
                    for ordinal in &summary.arguments {
                        charge(work, span)?;
                        let argument = args.get(*ordinal).ok_or_else(|| {
                            problem(
                                "This stored type has incomplete generic arguments.",
                                span,
                                "Comparison safety requires the checked nominal instantiation.",
                            )
                        })?;
                        pending.push_back((argument.clone(), depth + 1));
                    }
                }
                Ty::Named(name, _) if matches!(name.as_str(), "Cell" | "Stream") => {
                    result.impossible = true
                }
                Ty::Named(name, _)
                    if rava_core::resources::shape(name)
                        .is_some_and(|shape| shape.kind == "opaque") =>
                {
                    result.impossible |= !comparable_opaque(name);
                }
                Ty::Named(name, _) if matches!(name.as_str(), "Nat" | "Index" | "Position") => {}
                // A bundled carrier is comparison-safe only when it offers equality.
                Ty::Named(name, _) if crate::standard_intrinsics::carrier_of(name).is_some() => {
                    result.impossible |= !crate::standard_intrinsics::carrier_of(name)
                        .is_some_and(|carrier| carrier.equality);
                }
                Ty::Named(..) => match self.representation_members(&ty, span)? {
                    Some(members) => {
                        for (_, member, _) in members {
                            charge(work, span)?;
                            pending.push_back((member, depth + 1));
                        }
                    }
                    None => result.impossible = true,
                },
                Ty::Int | Ty::Number | Ty::String | Ty::Bool | Ty::Unit => {}
            }
        }
        Ok(result)
    }

    fn comparison_children(
        &self,
        ty: &Ty,
        capability: Requirement,
        span: Span,
        work: &mut usize,
    ) -> Result<(bool, Vec<CapabilityChild>), Diagnostic> {
        if let Ty::Named(name, args) = ty
            && let Some(concept) = self.checked_concept(name)
        {
            match &concept.comparison {
                CheckedComparison::None => return Ok((false, vec![])),
                CheckedComparison::Selected(selection) => {
                    if capability == Requirement::Order
                        && selection.capability != ast::ComparisonCapability::Order
                    {
                        return Ok((false, vec![]));
                    }
                    let safety = self.stored_safety_bounded(ty, span, work)?;
                    if safety.impossible {
                        return Ok((false, vec![]));
                    }
                    self.comparison_safety.borrow_mut().extend(safety.rigids);
                    let substitution = concept
                        .parameters
                        .iter()
                        .copied()
                        .zip(args.iter().cloned())
                        .collect();
                    // Ordered selection has one contract for both capabilities.
                    let result_capability =
                        if selection.capability == ast::ComparisonCapability::Order {
                            Requirement::Order
                        } else {
                            Requirement::Equality
                        };
                    let mut children = vec![(
                        self.solver.expand(&selection.result, &substitution, span)?,
                        result_capability,
                        Some(selection.clause_span),
                        "comparison result".into(),
                        Some(selection.key_span),
                    )];
                    for (bound, requirement) in &selection.requirements {
                        children.push((
                            self.solver.expand(bound, &substitution, span)?,
                            *requirement,
                            Some(selection.clause_span),
                            "comparison requirement".into(),
                            Some(selection.key_span),
                        ));
                    }
                    return Ok((true, children));
                }
                CheckedComparison::Structural => {}
            }
        }
        let supported = match ty {
            Ty::Var(_) => {
                self.solver.determined(ty, span)?;
                false
            }
            Ty::Rigid { id, .. } => {
                matches!(self.rigid_requirements.get(id), Some(Requirement::Order))
                    || capability == Requirement::Equality
                        && matches!(self.rigid_requirements.get(id), Some(Requirement::Equality))
            }
            Ty::Int | Ty::Number | Ty::String => true,
            Ty::Bool | Ty::Unit => capability == Requirement::Equality,
            Ty::Never | Ty::Function(..) => false,
            Ty::Named(name, _) if crate::standard_intrinsics::carrier_of(name).is_some() => {
                capability == Requirement::Equality
                    && crate::standard_intrinsics::carrier_of(name).is_some_and(|carrier| carrier.equality)
            }
            Ty::Named(name, _) if matches!(name.as_str(), "Nat" | "Index" | "Position") => true,
            Ty::Named(name, _)
                if rava_core::resources::shape(name)
                    .is_some_and(|shape| shape.kind == "opaque") =>
            {
                matches!(name.as_str(), "Duration" | "Instant")
                    || capability == Requirement::Equality && comparable_opaque(name)
            }
            Ty::Named(name, _) if capability == Requirement::Order => {
                matches!(name.as_str(), "ArithmeticIssue" | "RangeIssue")
                    || self.checked_concept(name).is_some_and(|concept| matches!(&concept.members, CheckedMembers::Variant(cases) if cases.iter().all(|(_, payload, _)| payload.is_none())))
                    || matches!(self.declarations.get(name), Some(Declaration::Variant(v)) if v.cases.iter().all(|c| c.payload.is_none()))
            }
            Ty::Named(..) => {
                return match self.representation_members(ty, span)? {
                    Some(members) => Ok((
                        true,
                        members
                            .into_iter()
                            .map(|(role, ty, at)| (ty, capability, None, role, at))
                            .collect(),
                    )),
                    None => Ok((false, vec![])),
                };
            }
        };
        Ok((supported, vec![]))
    }

    pub(in super::super) fn comparison_failure(
        &self,
        ty: &Ty,
        capability: Requirement,
        span: Span,
    ) -> Result<Option<ConstraintFailure>, Diagnostic> {
        self.comparison_failure_with_work(ty, capability, span, &mut 0)
    }

    /// Assistance proves only candidates within its remaining work allowance.
    /// The clone isolates comparison safety, source facts and type requests.
    pub(super) fn comparison_candidate_support(
        &self,
        ty: &Ty,
        capability: Requirement,
        span: Span,
    ) -> bool {
        if !self.assistance_enabled || self.assistance_work.get() >= 50_000 {
            return false;
        }
        // Match the checked transaction's accounting for an isolated checker.
        let remaining = 50_000usize.saturating_sub(self.assistance_work.get());
        let copied = self.solver.clone_work(remaining).saturating_add(
            self.module
                .tokens
                .len()
                .saturating_mul(self.functions.len() + 1),
        );
        if !self.charge_assistance(copied) {
            return false;
        }
        let trial = self.clone();
        let remaining = 50_000usize.saturating_sub(self.assistance_work.get());
        let start = MAX_INFERENCE_WORK - remaining.min(MAX_INFERENCE_WORK);
        let mut work = start;
        let result = trial.comparison_failure_with_work(ty, capability, span, &mut work);
        let nested_assistance = trial
            .assistance_work
            .get()
            .saturating_sub(self.assistance_work.get());
        let within_budget =
            self.charge_assistance(work.saturating_sub(start).saturating_add(nested_assistance));
        within_budget && matches!(result, Ok(None))
    }

    pub(in crate::elaboration) fn comparison_failure_with_work(
        &self,
        ty: &Ty,
        capability: Requirement,
        span: Span,
        work: &mut usize,
    ) -> Result<Option<ConstraintFailure>, Diagnostic> {
        let ty = self.solver.resolve_checked(ty, span)?;
        let mut nodes = vec![Node {
            ty: ty.clone(),
            capability,
            edges: vec![],
            supported: true,
            parent: None,
            depth: 0,
        }];
        let mut indexes = BTreeMap::from([((ty, capability), 0)]);
        let mut cursor = 0;
        while cursor < nodes.len() {
            charge(work, span)?;
            let (supported, children) =
                self.comparison_children(&nodes[cursor].ty, nodes[cursor].capability, span, work)?;
            nodes[cursor].supported = supported;
            for (child, required, selected, role, origin) in children {
                charge(work, span)?;
                let child = self.solver.resolve_checked(&child, span)?;
                let key = (child.clone(), required);
                let index = if let Some(index) = indexes.get(&key) {
                    *index
                } else {
                    let depth = nodes[cursor].depth + 1;
                    if depth >= MAX_TYPE_DEPTH {
                        return Err(type_diagnostics::limit(
                            "comparison capability depth",
                            MAX_TYPE_DEPTH,
                            depth,
                            "R015",
                            span,
                        ));
                    }
                    if nodes.len() >= MAX_MATERIALIZED_TYPE_NODES {
                        return Err(type_diagnostics::limit(
                            "comparison capability expansion",
                            MAX_MATERIALIZED_TYPE_NODES,
                            nodes.len() + 1,
                            "R015",
                            span,
                        ));
                    }
                    let index = nodes.len();
                    indexes.insert(key, index);
                    nodes.push(Node {
                        ty: child,
                        capability: required,
                        edges: vec![],
                        supported: true,
                        parent: Some((cursor, role, origin)),
                        depth,
                    });
                    index
                };
                nodes[cursor].edges.push(Edge {
                    target: index,
                    selected,
                });
            }
            cursor += 1;
        }
        if let Some(component) = selected_cycle(&nodes, work, span)? {
            let mut diagnostic = problem(
                "This comparison depends on itself through a selected key.",
                span,
                "Every comparison-key result and explicit bound must have a finite capability proof.",
            );
            let owner = self
                .standard_intrinsics
                .source_ownership()?
                .and_then(|t| t.owner(span.file(), span.revision()));
            let table = self.standard_intrinsics.source_ownership()?;
            let presentation = presentation::Presentation::prepare_iter(
                self.presentation_context(),
                span,
                component.iter().map(|index| &nodes[*index].ty),
                std::iter::empty(),
            )?;
            let mut visible = presentation.vector(component.len())?;
            let clause_capacity = component
                .iter()
                .map(|index| nodes[*index].edges.len())
                .sum();
            let mut clauses = presentation.vector(clause_capacity)?;
            for index in &component {
                let node = &nodes[*index];
                if self.may_show_representation(&node.ty, span) {
                    visible.push(presentation.ty(&node.ty)?);
                }
                for edge in &node.edges {
                    if component.contains(&edge.target)
                        && let Some(at) = edge.selected
                        && table.and_then(|t| t.owner(at.file(), at.revision())) == owner
                        && owner.is_some()
                    {
                        clauses.push(at);
                    }
                }
            }
            if let Some(evidence) = &mut diagnostic.explanation {
                evidence.fact(
                    FactValue::Cycle {
                        kind: "selected comparison capability".into(),
                        nodes: visible,
                    },
                    Some(span),
                );
            }
            clauses.sort_unstable_by_key(|at| {
                (at.file(), at.revision(), at.range().start, at.range().end)
            });
            clauses.dedup();
            for at in clauses {
                if at != span {
                    diagnostic.labels.push(rava_source::Label {
                        span: at,
                        primary: false,
                        message: "This selection participates in the comparison cycle.".into(),
                    });
                }
            }
            return Err(diagnostic);
        }
        if let Some(mut index) = nodes.iter().position(|node| !node.supported) {
            let failed = nodes[index].ty.clone();
            let mut path = Vec::new();
            let mut origin = None;
            let mut visible = self.may_show_representation(&failed, span);
            while let Some((parent, role, at)) = &nodes[index].parent {
                visible &= self.may_show_representation(&nodes[*parent].ty, span);
                path.push(role.clone());
                origin = origin.or(*at);
                index = *parent;
            }
            path.reverse();
            return Ok(Some(if visible {
                ConstraintFailure {
                    ty: failed,
                    path,
                    origin,
                }
            } else {
                ConstraintFailure {
                    ty: nodes[0].ty.clone(),
                    path: vec![],
                    origin: None,
                }
            }));
        }
        Ok(None)
    }

    pub(in super::super) fn check_inferred_comparison_safety(&self) -> Result<(), Diagnostic> {
        self.check_inferred_comparison_safety_with_work(&mut 0)
    }

    pub(in crate::elaboration) fn check_inferred_comparison_safety_with_work(
        &self,
        work: &mut usize,
    ) -> Result<(), Diagnostic> {
        loop {
            let before = self.comparison_safety.borrow().len();
            for (index, arguments, span) in &self.generic_instances {
                let signature = self.checked_signature(*index)?;
                for (rigid, argument) in signature.rigids.iter().zip(arguments) {
                    charge(work, *span)?;
                    if !self.comparison_safety.borrow().contains(rigid) {
                        continue;
                    }
                    let safe = self.stored_safety_bounded(argument, *span, work)?;
                    if safe.impossible {
                        return Err(problem(
                            "This call would compare a value that contains mutable, affine or function storage.",
                            *span,
                            "The selected comparison needs comparison-safe stored values, including hidden fields.",
                        ));
                    }
                    self.comparison_safety.borrow_mut().extend(safe.rigids);
                }
            }
            if self.comparison_safety.borrow().len() == before {
                return Ok(());
            }
        }
    }
}

/// Iterative Kosaraju decomposition, bounded by the shared proof work counter.
fn selected_cycle(
    nodes: &[Node],
    work: &mut usize,
    span: Span,
) -> Result<Option<BTreeSet<usize>>, Diagnostic> {
    let mut visited = vec![false; nodes.len()];
    let mut order = Vec::with_capacity(nodes.len());
    let mut reverse = vec![Vec::new(); nodes.len()];
    for (source, node) in nodes.iter().enumerate() {
        for edge in &node.edges {
            charge(work, span)?;
            reverse[edge.target].push(source);
        }
    }
    for start in 0..nodes.len() {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        let mut stack = vec![(start, 0)];
        while let Some((node, next)) = stack.last_mut() {
            charge(work, span)?;
            if let Some(edge) = nodes[*node].edges.get(*next) {
                *next += 1;
                if !visited[edge.target] {
                    visited[edge.target] = true;
                    stack.push((edge.target, 0));
                }
            } else {
                order.push(*node);
                stack.pop();
            }
        }
    }
    visited.fill(false);
    for start in order.into_iter().rev() {
        if visited[start] {
            continue;
        }
        let mut component = BTreeSet::new();
        let mut stack = vec![start];
        visited[start] = true;
        while let Some(node) = stack.pop() {
            charge(work, span)?;
            component.insert(node);
            for parent in &reverse[node] {
                if !visited[*parent] {
                    visited[*parent] = true;
                    stack.push(*parent);
                }
            }
        }
        if component.iter().any(|i| {
            nodes[*i]
                .edges
                .iter()
                .any(|edge| edge.selected.is_some() && component.contains(&edge.target))
        }) {
            return Ok(Some(component));
        }
    }
    Ok(None)
}
