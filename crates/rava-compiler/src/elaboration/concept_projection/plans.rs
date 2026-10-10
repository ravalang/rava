//! Bounded comparison obligations. Plan IDs remain stable as carriers are added.
use super::*;
use std::collections::VecDeque;

#[derive(Clone)]
enum Shape {
    None,
    Legacy,
    Structural(Vec<Type>, ContainerRule),
    Selected(Option<FunctionId>, Type),
}

fn bad(span: Span) -> Diagnostic {
    failure(core::verification::Check::ConceptPlanInvalid, span)
}
fn fields(types: &Types, ty: Type) -> Vec<Type> {
    match ty {
        Type::Record(id) => types.records[id.0].fields.iter().map(|f| f.ty).collect(),
        Type::Variant(id) => types.variants[id.0]
            .cases
            .iter()
            .filter_map(|c| c.payload)
            .collect(),
        _ => Vec::new(),
    }
}
fn field(types: &Types, ty: Type, at: usize, span: Span) -> Result<Type, Diagnostic> {
    let Type::Record(id) = ty else {
        return Err(bad(span));
    };
    types
        .records
        .get(id.0)
        .and_then(|r| r.fields.get(at))
        .map(|f| f.ty)
        .ok_or_else(|| bad(span))
}
fn list_element(types: &Types, ty: Type, span: Span) -> Result<Type, Diagnostic> {
    let Type::Variant(id) = ty else {
        return Err(bad(span));
    };
    let link = types
        .variants
        .get(id.0)
        .and_then(|v| v.cases.get(1))
        .and_then(|c| c.payload)
        .ok_or_else(|| bad(span))?;
    field(types, link, 0, span)
}
fn native_order(meta: &TypeMetadata) -> bool {
    meta.nominal.as_ref().is_some_and(|n| matches!(&n.declaration.module,
        rava_source::identity::ModuleIdentity::Core { catalog_digest } if catalog_digest == rava_stdlib::CORE_CATALOG_DIGEST)
        && matches!(n.declaration.name.first().map(String::as_str), Some("Nat" | "Index" | "Position" | "Instant" | "Duration")))
}
fn shape(
    types: &Types,
    meta: Option<&TypeMetadata>,
    ty: Type,
    capability: ComparisonCapability,
    span: Span,
) -> Result<Shape, Diagnostic> {
    let Some(meta) = meta else {
        return Ok(
            if capability == ComparisonCapability::Equality
                || matches!(ty, Type::Int | Type::Number | Type::String)
            {
                Shape::Legacy
            } else {
                Shape::None
            },
        );
    };
    let semantics = meta.semantics.as_ref().ok_or_else(|| bad(span))?;
    if !semantics.safety.comparison_safe {
        return Ok(Shape::None);
    }
    Ok(match &semantics.comparison {
        ComparisonSemantics::None => Shape::None,
        ComparisonSemantics::EqualityKey { .. } if capability == ComparisonCapability::Order => {
            Shape::None
        }
        ComparisonSemantics::EqualityKey { function, result }
        | ComparisonSemantics::OrderedKey { function, result } => {
            Shape::Selected(*function, *result)
        }
        ComparisonSemantics::Structural | ComparisonSemantics::ExistingBuiltin { .. } => {
            if capability == ComparisonCapability::Order {
                if core::supports_order(ty, &types.variants) || native_order(meta) {
                    Shape::Legacy
                } else {
                    Shape::None
                }
            } else if matches!(meta.role, TypeRole::RuntimeOpaque | TypeRole::Text)
                || meta.role.is_carrier()
                || native_order(meta)
            {
                Shape::Legacy
            } else {
                let (children, rule) = match meta.role {
                    TypeRole::List => (vec![list_element(types, ty, span)?], ContainerRule::List),
                    TypeRole::Set => (
                        vec![list_element(types, field(types, ty, 0, span)?, span)?],
                        ContainerRule::Set,
                    ),
                    TypeRole::Dictionary => {
                        let pair = list_element(types, field(types, ty, 0, span)?, span)?;
                        (
                            vec![field(types, pair, 0, span)?, field(types, pair, 1, span)?],
                            ContainerRule::Dictionary,
                        )
                    }
                    _ => (
                        fields(types, ty),
                        match ty {
                            Type::Record(_) => ContainerRule::Record,
                            Type::Variant(_) => ContainerRule::Variant,
                            _ => return Err(bad(span)),
                        },
                    ),
                };
                Shape::Structural(children, rule)
            }
        }
    })
}

/// Extend, then re-evaluate obligations without moving existing entries. C07's
/// generated carrier types join after helper discovery and before instantiation.
pub(super) fn extend(
    types: &Types,
    metadata: &[TypeMetadata],
    facts: &[SourceConcept],
    plans: &mut Vec<ComparisonPlan>,
    span: Span,
) -> Result<(), Diagnostic> {
    let mut index: BTreeMap<_, _> = plans
        .iter()
        .enumerate()
        .map(|(i, p)| ((p.ty, p.capability), PlanId(i)))
        .collect();
    if index.len() != plans.len() {
        return Err(bad(span));
    }
    let all: Vec<_> = [
        Type::Int,
        Type::Bool,
        Type::Unit,
        Type::Number,
        Type::String,
    ]
    .into_iter()
    .chain((0..types.records.len()).map(|i| Type::Record(core::RecordId(i))))
    .chain((0..types.variants.len()).map(|i| Type::Variant(core::VariantId(i))))
    .collect();
    if all.len().saturating_mul(2) > core::MAX_SEMANTIC_FACTS {
        return Err(failure(
            core::verification::Check::ConceptBudgetExceeded,
            span,
        ));
    }
    let kinds: BTreeMap<_, _> = all.iter().map(|t| (t.native_kind(), *t)).collect();
    let metadata: BTreeMap<_, _> = metadata.iter().map(|m| (m.ty, m)).collect();
    let facts: BTreeMap<_, _> = facts.iter().map(|f| (&f.declaration, f)).collect();
    for ty in all {
        for capability in [ComparisonCapability::Equality, ComparisonCapability::Order] {
            index.entry((ty, capability)).or_insert_with(|| {
                let id = PlanId(plans.len());
                plans.push(ComparisonPlan {
                    ty,
                    capability,
                    kind: PlanKind::None,
                });
                id
            });
        }
    }
    let shapes = plans
        .iter()
        .map(|p| {
            shape(
                types,
                metadata.get(&p.ty).copied(),
                p.ty,
                p.capability,
                span,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut execution = vec![Vec::new(); plans.len()];
    let mut parents = vec![Vec::new(); plans.len()];
    let mut edges = 0usize;
    for (i, (plan, shape)) in plans.iter().zip(&shapes).enumerate() {
        let children: &[Type] = match shape {
            Shape::Structural(children, _) => children,
            Shape::Selected(_, result) => std::slice::from_ref(result),
            _ => &[],
        };
        for child in children {
            execution[i].push(
                *index
                    .get(&(*child, plan.capability))
                    .ok_or_else(|| bad(span))?,
            );
        }
        let mut obligations = execution[i].clone();
        if let Shape::Selected(_, result) = shape {
            let nominal = metadata
                .get(&plan.ty)
                .and_then(|m| m.nominal.as_ref())
                .ok_or_else(|| bad(span))?;
            let fact = facts.get(&nominal.declaration).ok_or_else(|| bad(span))?;
            let requirements = match &fact.comparison {
                SourceComparison::EqualityKey { requirements, .. } => requirements,
                SourceComparison::OrderedKey { requirements, .. } => {
                    if plan.capability == ComparisonCapability::Equality {
                        obligations.push(
                            *index
                                .get(&(*result, ComparisonCapability::Order))
                                .ok_or_else(|| bad(span))?,
                        );
                    }
                    requirements
                }
                _ => return Err(bad(span)),
            };
            for requirement in requirements {
                let argument = nominal
                    .arguments
                    .get(requirement.argument)
                    .and_then(|kind| kinds.get(kind))
                    .ok_or_else(|| bad(span))?;
                obligations.push(
                    *index
                        .get(&(*argument, requirement.capability))
                        .ok_or_else(|| bad(span))?,
                );
            }
        }
        edges = edges
            .checked_add(obligations.len())
            .filter(|n| *n <= core::MAX_SEMANTIC_FACTS)
            .ok_or_else(|| failure(core::verification::Check::ConceptBudgetExceeded, span))?;
        for child in obligations {
            parents[child.0].push(i);
        }
    }
    // Greatest fixed point: ordinary recursive storage is valid. An unavailable
    // leaf removes every parent obligation that depends on it.
    let mut supported: Vec<_> = shapes.iter().map(|s| !matches!(s, Shape::None)).collect();
    let mut queue: VecDeque<_> = supported
        .iter()
        .enumerate()
        .filter_map(|(i, s)| (!s).then_some(i))
        .collect();
    while let Some(child) = queue.pop_front() {
        for parent in &parents[child] {
            if supported[*parent] {
                supported[*parent] = false;
                queue.push_back(*parent);
            }
        }
    }
    for (i, plan) in plans.iter_mut().enumerate() {
        plan.kind = if !supported[i] {
            PlanKind::None
        } else {
            match &shapes[i] {
                Shape::None => PlanKind::None,
                Shape::Legacy => PlanKind::Legacy,
                Shape::Structural(_, rule) => PlanKind::Structural {
                    children: execution[i].clone(),
                    rule: *rule,
                },
                Shape::Selected(function, result) => PlanKind::SelectedKey {
                    function: function.ok_or_else(|| bad(span))?,
                    result: *result,
                    result_plan: execution[i][0],
                },
            }
        };
    }
    Ok(())
}
