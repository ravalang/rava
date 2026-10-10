//! Argument-relative concept guarantees, derived from complete checked storage.
use super::*;
use std::collections::VecDeque;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Formula {
    impossible: bool,
    arguments: BTreeSet<ArgumentRequirement>,
    value_dependent: bool,
}
impl Formula {
    fn join(&mut self, other: &Self) {
        self.impossible |= other.impossible;
        self.arguments.extend(other.arguments.iter().cloned());
        self.value_dependent |= other.value_dependent;
    }
    fn eligibility(self) -> Eligibility {
        if self.impossible {
            Eligibility::No
        } else if self.arguments.is_empty() && !self.value_dependent {
            Eligibility::Yes
        } else {
            Eligibility::Dependent {
                arguments: self.arguments.into_iter().collect(),
                value_dependent: self.value_dependent,
            }
        }
    }
}
fn limit(name: &str, maximum: usize, observed: usize, span: Span) -> Diagnostic {
    use rava_source::diagnostic::{Explanation, FactValue, Reason};
    let mut explanation = Explanation::new(Reason::MetadataLimit);
    explanation.fact(
        FactValue::Source {
            name: "checked declaration".into(),
            byte_offset: Some(span.range().start),
            byte_length: Some(span.range().len()),
        },
        Some(span),
    );
    explanation.fact(
        FactValue::Budget {
            name: name.into(),
            maximum: Some(maximum as u64),
            observed: Some(observed as u64),
        },
        Some(span),
    );
    Diagnostic::at(
        "E_METADATA",
        "R068",
        "The checked concept summary exceeds its limit.",
        span,
    )
    .explained(explanation)
}
fn work(total: &mut usize, span: Span) -> Result<(), Diagnostic> {
    *total = total.saturating_add(1);
    if *total > MAX_INFERENCE_WORK {
        return Err(limit(
            "checked concept summary work",
            MAX_INFERENCE_WORK,
            *total,
            span,
        ));
    }
    Ok(())
}
fn comparable(name: &str) -> bool {
    matches!(
        name,
        "Bytes"
            | "RelativePath"
            | "CivilTime"
            | "Duration"
            | "Instant"
            | "Html"
            | "Markdown"
            | "Ui"
            | "SafeUrl"
    )
}
fn members(checker: &Checker<'_>, ty: &Ty, span: Span) -> Result<Vec<Ty>, Diagnostic> {
    let Ty::Named(name, args) = ty else {
        return Ok(vec![]);
    };
    if let Some(concept) = checker.checked_concept(name) {
        return match &concept.members {
            super::super::concepts::CheckedMembers::Record(_) => checker
                .fields(ty, span)
                .map(|fields| fields.into_iter().map(|(_, ty, _)| ty).collect()),
            super::super::concepts::CheckedMembers::Variant(_) => checker
                .cases(ty, span)
                .map(|cases| cases.into_iter().filter_map(|(_, ty)| ty).collect()),
        };
    }
    if matches!(
        name.as_str(),
        "List" | "Option" | "Outcome" | "Pair" | "Set" | "Dictionary"
    ) {
        return Ok(args.clone());
    }
    if let Some(fields) = resources::fields(name, args, true) {
        return Ok(fields.into_iter().map(|(_, ty)| ty).collect());
    }
    if let Some(cases) = resources::cases(name, args) {
        return Ok(cases.into_iter().filter_map(|(_, ty)| ty).collect());
    }
    if let Ok(fields) = checker.fields(ty, span) {
        return Ok(fields.into_iter().map(|(_, ty, _)| ty).collect());
    }
    if let Ok(cases) = checker.cases(ty, span) {
        return Ok(cases.into_iter().filter_map(|(_, ty)| ty).collect());
    }
    // A bundled carrier's kernel stores no checked members.
    if crate::standard_intrinsics::carrier_of(name).is_some() {
        return Ok(vec![]);
    }
    Err(failure(
        "This concept has no checked storage description.",
        span,
    ))
}
type Edge = (Ty, Property, bool);
fn children(
    checker: &Checker<'_>,
    ty: &Ty,
    property: Property,
    span: Span,
) -> Result<(Formula, Vec<Edge>), Diagnostic> {
    use Property::*;
    let mut seed = Formula::default();
    let mut edges = vec![];
    let no = || {
        Ok((
            Formula {
                impossible: true,
                ..Default::default()
            },
            vec![],
        ))
    };
    match ty {
        Ty::Rigid { id, .. } | Ty::Var(id) => {
            seed.arguments.insert(ArgumentRequirement {
                ordinal: *id,
                property,
            });
        }
        Ty::Function(..) => match property {
            Equality | Order | ComparisonSafe => return no(),
            Transferable => seed.value_dependent = true,
            Copyable => {}
        },
        Ty::Never => return no(),
        Ty::Int | Ty::String | Ty::Number => {}
        Ty::Bool | Ty::Unit => {
            if property == Order {
                return no();
            }
        }
        Ty::Named(name, args) => {
            if matches!(name.as_str(), "Nat" | "Index" | "Position") {
                return Ok((seed, edges));
            }
            if let Some(concept) = checker.checked_concept(name)
                && matches!(property, Equality | Order)
            {
                match &concept.comparison {
                    super::super::concepts::CheckedComparison::None => return no(),
                    super::super::concepts::CheckedComparison::Selected(selection) => {
                        let ordered = selection.capability == ast::ComparisonCapability::Order;
                        if property == Order && !ordered {
                            return no();
                        }
                        let substitution = concept
                            .parameters
                            .iter()
                            .copied()
                            .zip(args.iter().cloned())
                            .collect();
                        edges.push((ty.clone(), ComparisonSafe, false));
                        edges.push((
                            checker
                                .solver
                                .expand(&selection.result, &substitution, span)?,
                            if ordered { Order } else { Equality },
                            true,
                        ));
                        for (bound, requirement) in &selection.requirements {
                            let property = match requirement {
                                Requirement::Equality => Equality,
                                Requirement::Order => Order,
                                _ => {
                                    return Err(failure(
                                        "A comparison key has an unsupported checked prerequisite.",
                                        span,
                                    ));
                                }
                            };
                            edges.push((
                                checker.solver.expand(bound, &substitution, span)?,
                                property,
                                true,
                            ));
                        }
                        return Ok((seed, edges));
                    }
                    super::super::concepts::CheckedComparison::Structural => {}
                }
            }
            let opaque = rava_core::resources::shape(name).is_some_and(|s| s.kind == "opaque");
            match property {
                Equality | Order => {
                    if name == crate::standard_intrinsics::ARGUMENTS_KERNEL {
                        if property == Order {
                            return no();
                        }
                        return Ok((seed, edges));
                    }
                    if matches!(name.as_str(), "Nat" | "Index" | "Position") {
                        return Ok((seed, edges));
                    }
                    if opaque {
                        if !(matches!(name.as_str(), "Duration" | "Instant")
                            || property == Equality && comparable(name))
                        {
                            return no();
                        }
                        return Ok((seed, edges));
                    }
                    if property == Order {
                        if matches!(name.as_str(), "ArithmeticIssue" | "RangeIssue")
                            || checker.checked_concept(name).is_some_and(|concept| matches!(&concept.members, super::super::concepts::CheckedMembers::Variant(cases) if cases.iter().all(|(_, payload, _)| payload.is_none())))
                            || matches!(checker.declarations.get(name),Some(Declaration::Variant(v)) if v.cases.iter().all(|c|c.payload.is_none()))
                        {
                            return Ok((seed, edges));
                        }
                        return no();
                    }
                }
                ComparisonSafe => {
                    if matches!(name.as_str(), "Cell" | "Stream") || opaque && !comparable(name) {
                        return no();
                    }
                }
                Copyable => {
                    if name == "Stream" {
                        return no();
                    }
                }
                Transferable => {
                    if matches!(name.as_str(), "Cell" | "Stream") {
                        return no();
                    }
                }
            }
            edges.extend(
                members(checker, ty, span)?
                    .into_iter()
                    .map(|t| (t, property, false)),
            );
        }
    }
    Ok((seed, edges))
}
struct Node {
    ty: Ty,
    property: Property,
    seed: Formula,
    edges: Vec<(usize, bool)>,
    depth: usize,
}
fn derive(
    checker: &Checker<'_>,
    ty: &Ty,
    property: Property,
    span: Span,
    total: &mut usize,
) -> Result<Formula, Diagnostic> {
    let mut nodes = vec![Node {
        ty: ty.clone(),
        property,
        seed: Formula::default(),
        edges: vec![],
        depth: 0,
    }];
    let mut indexes = BTreeMap::from([((ty.clone(), property), 0)]);
    let mut cursor = 0;
    while cursor < nodes.len() {
        work(total, span)?;
        let (seed, edges) = children(checker, &nodes[cursor].ty, nodes[cursor].property, span)?;
        nodes[cursor].seed = seed;
        for (ty, property, selected) in edges {
            work(total, span)?;
            let key = (ty.clone(), property);
            let index = if let Some(index) = indexes.get(&key) {
                *index
            } else {
                let depth = nodes[cursor].depth + 1;
                projection_depth(depth, span)?;
                if nodes.len() >= MAX_MATERIALIZED_TYPE_NODES {
                    return Err(limit(
                        "checked concept summary nodes",
                        MAX_MATERIALIZED_TYPE_NODES,
                        nodes.len() + 1,
                        span,
                    ));
                }
                let index = nodes.len();
                indexes.insert(key, index);
                nodes.push(Node {
                    ty,
                    property,
                    seed: Formula::default(),
                    edges: vec![],
                    depth,
                });
                index
            };
            nodes[cursor].edges.push((index, selected));
        }
        cursor += 1;
    }
    let mut parents = vec![vec![]; nodes.len()];
    for (i, node) in nodes.iter().enumerate() {
        for (child, _) in &node.edges {
            parents[*child].push(i);
        }
    }
    // A structural cycle is a greatest fixed point. Any selected edge in a cycle
    // requires an unavailable finite comparison proof.
    for (i, node) in nodes.iter().enumerate() {
        for (target, selected) in &node.edges {
            if !selected {
                continue;
            }
            let mut seen = BTreeSet::new();
            let mut pending = vec![*target];
            while let Some(j) = pending.pop() {
                work(total, span)?;
                if j == i {
                    return Ok(Formula {
                        impossible: true,
                        ..Default::default()
                    });
                }
                if seen.insert(j) {
                    pending.extend(nodes[j].edges.iter().map(|(k, _)| *k));
                }
            }
        }
    }
    let mut values: Vec<_> = nodes.iter().map(|n| n.seed.clone()).collect();
    let mut pending: VecDeque<_> = (0..nodes.len()).collect();
    while let Some(child) = pending.pop_front() {
        for parent in &parents[child] {
            work(total, span)?;
            let prior = values[*parent].clone();
            let value = values[child].clone();
            values[*parent].join(&value);
            if values[*parent] != prior {
                pending.push_back(*parent);
            }
        }
    }
    Ok(values.remove(0))
}
fn eligibility(
    checker: &Checker<'_>,
    ty: &Ty,
    property: Property,
    span: Span,
    total: &mut usize,
) -> Result<Eligibility, Diagnostic> {
    let Ty::Named(name, args) = ty else {
        return Ok(derive(checker, ty, property, span, total)?.eligibility());
    };
    let template = Ty::named(
        name,
        (0..args.len())
            .map(|i| Ty::rigid(i, format!("T{i}")))
            .collect(),
    );
    let generic = derive(checker, &template, property, span, total)?;
    if generic.impossible {
        return Ok(Eligibility::No);
    }
    let mut concrete = Formula {
        value_dependent: generic.value_dependent,
        ..Default::default()
    };
    for requirement in generic.arguments {
        let arg = args
            .get(requirement.ordinal)
            .ok_or_else(|| failure("A concept prerequisite has no owning type argument.", span))?;
        let checked = derive(checker, arg, requirement.property, span, total)?;
        concrete.impossible |= checked.impossible;
        concrete.value_dependent |= checked.value_dependent;
        if !checked.arguments.is_empty() {
            concrete.arguments.insert(requirement);
        }
    }
    Ok(concrete.eligibility())
}
pub(super) fn safety(
    checker: &Checker<'_>,
    ty: &Ty,
    span: Span,
    total: &mut usize,
) -> Result<SafetyContract, Diagnostic> {
    Ok(SafetyContract {
        copyable: eligibility(checker, ty, Property::Copyable, span, total)?,
        comparison_safe: eligibility(checker, ty, Property::ComparisonSafe, span, total)?,
        transferable: eligibility(checker, ty, Property::Transferable, span, total)?,
    })
}
pub(super) fn contract(
    p: &Projector<'_, '_>,
    ty: &Ty,
    opaque: bool,
    total: &mut usize,
) -> Result<NamedTypeContract, Diagnostic> {
    let (representation, construction, layout_visibility, mode) = if let Ty::Named(name, _) = ty
        && let Some(c) = p.checker.checked_concept(name)
    {
        use super::super::concepts as source;
        let own = p
            .owned
            .is_some_and(|owners| owners.contains(&c.declaration.module));
        let representation = if c.representation == source::Representation::Closed {
            Representation::Closed
        } else {
            Representation::Ordinary
        };
        let private = p.calls.declarations.get(name).is_some_and(|o| !o.public);
        let construction = if c.construction == source::Construction::Owner || private {
            Construction::Owner
        } else {
            Construction::Public
        };
        let partial = matches!(&c.members,source::CheckedMembers::Record(fields) if fields.iter().any(|f|f.access==source::MemberAccess::Owner));
        let visibility = if opaque {
            LayoutVisibility::Hidden
        } else if partial && !own {
            LayoutVisibility::Partial
        } else {
            LayoutVisibility::Complete
        };
        let mode = match &c.comparison {
            source::CheckedComparison::Structural => ComparisonMode::Structural,
            source::CheckedComparison::None => ComparisonMode::None,
            source::CheckedComparison::Selected(s) => {
                if s.capability == ast::ComparisonCapability::Order {
                    ComparisonMode::OrderedKey
                } else {
                    ComparisonMode::EqualityKey
                }
            }
        };
        (representation, construction, visibility, mode)
    } else {
        let (name, has_layout) = match ty {
            Ty::Named(name, _) => (
                name.as_str(),
                !opaque
                    && (p.checker.fields(ty, p.span).is_ok()
                        || p.checker.cases(ty, p.span).is_ok()),
            ),
            _ => ("", false),
        };
        let construction = if opaque
            || matches!(
                name,
                "Nat" | "Index" | "Position" | "FiniteDecimal" | "ValidatedTree"
            )
            || rava_core::resources::shape(name).is_some_and(|s| !s.constructible)
        {
            Construction::Runtime
        } else {
            Construction::Public
        };
        let visibility = if opaque {
            LayoutVisibility::Hidden
        } else if has_layout {
            LayoutVisibility::Complete
        } else {
            LayoutVisibility::Inapplicable
        };
        (
            Representation::Builtin,
            construction,
            visibility,
            ComparisonMode::Builtin,
        )
    };
    Ok(NamedTypeContract {
        representation,
        construction,
        layout_visibility,
        comparison: ComparisonContract {
            mode,
            equality: eligibility(p.checker, ty, Property::Equality, p.span, total)?,
            order: eligibility(p.checker, ty, Property::Order, p.span, total)?,
        },
        safety: safety(p.checker, ty, p.span, total)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn summary_budget_preserves_original_source_and_exact_work_limit() {
        use rava_source::{SourceLimit, SourceStore, diagnostic::FactValue};
        let source = SourceStore::default()
            .add(
                "concept.rava",
                b"type Value has\n  amount of Int\n",
                SourceLimit::default(),
            )
            .unwrap();
        let span = source.span(5..10).unwrap();
        let mut total = MAX_INFERENCE_WORK - 1;
        work(&mut total, span).unwrap();
        let error = work(&mut total, span).unwrap_err();
        assert_eq!(error.labels[0].span, span);
        assert!(error.explanation.unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::Budget { name, maximum: Some(maximum), observed: Some(observed) } if name == "checked concept summary work" && *maximum == MAX_INFERENCE_WORK as u64 && *observed == MAX_INFERENCE_WORK as u64 + 1)));
    }
}
