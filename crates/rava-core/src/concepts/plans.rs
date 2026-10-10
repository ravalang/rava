use super::*;
use crate::{TypeRole, source_ownership::SourceDerivation};
use rava_source::identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind};
use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};

pub(super) type Index = BTreeMap<(Type, ComparisonCapability), PlanId>;
#[derive(Clone)]
enum Expected {
    None,
    Legacy,
    Structural(Vec<Type>, ContainerRule),
    Selected(Option<FunctionId>, Type),
}
pub(super) fn valid_source_result(form: &InlineType, owner: &SymbolKey, count: usize) -> bool {
    match form {
        InlineType::Parameter {
            owner: actual,
            ordinal,
        } => actual == owner && *ordinal < count,
        InlineType::Named { arguments, .. } => arguments
            .iter()
            .all(|a| valid_source_result(a, owner, count)),
        InlineType::Function {
            parameters, result, ..
        } => {
            parameters
                .iter()
                .all(|p| valid_source_result(&p.ty, owner, count))
                && valid_source_result(result, owner, count)
        }
        InlineType::Validated { value, .. } => valid_source_result(value, owner, count),
        InlineType::Opaque { .. } => false,
    }
}
fn concrete_form(program: &VerifiedProgram, kind: u32) -> Option<Cow<'_, InlineType>> {
    if kind <= 4 {
        Some(Cow::Owned(InlineType::Named {
            declaration: SymbolKey {
                module: ModuleIdentity::Core {
                    catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
                },
                kind: SymbolKind::Builtin,
                name: vec![["Int", "Bool", "Unit", "Number", "String"][kind as usize].into()],
            },
            arguments: vec![],
            opaque: false,
        }))
    } else {
        program
            .metadata()
            .iter()
            .find(|m| m.ty.native_kind() == kind)?
            .form
            .as_ref()
            .map(Cow::Borrowed)
    }
}
fn result_matches(
    program: &VerifiedProgram,
    source: &InlineType,
    concrete: &InlineType,
    arguments: &[u32],
) -> bool {
    match (source, concrete) {
        (InlineType::Parameter { ordinal, .. }, actual) => arguments
            .get(*ordinal)
            .and_then(|kind| concrete_form(program, *kind))
            .is_some_and(|form| form.as_ref() == actual),
        (
            InlineType::Named {
                declaration,
                arguments: source,
                opaque,
            },
            InlineType::Named {
                declaration: actual,
                arguments: concrete,
                opaque: actual_opaque,
            },
        ) => {
            declaration == actual
                && opaque == actual_opaque
                && source.len() == concrete.len()
                && source
                    .iter()
                    .zip(concrete)
                    .all(|(s, c)| result_matches(program, s, c, arguments))
        }
        (
            InlineType::Function {
                parameters,
                result,
                effects,
            },
            InlineType::Function {
                parameters: actual,
                result: actual_result,
                effects: actual_effects,
            },
        ) => {
            effects == actual_effects
                && parameters.len() == actual.len()
                && parameters.iter().zip(actual).all(|(s, c)| {
                    s.label == c.label && result_matches(program, &s.ty, &c.ty, arguments)
                })
                && result_matches(program, result, actual_result, arguments)
        }
        (
            InlineType::Validated {
                value,
                rule,
                fingerprint,
            },
            InlineType::Validated {
                value: actual,
                rule: actual_rule,
                fingerprint: actual_fingerprint,
            },
        ) => {
            rule == actual_rule
                && fingerprint == actual_fingerprint
                && result_matches(program, value, actual, arguments)
        }
        _ => false,
    }
}
fn bad() -> VerificationError {
    err(V::ConceptPlanInvalid)
}
pub(super) fn field(
    program: &VerifiedProgram,
    ty: Type,
    index: usize,
) -> Result<Type, VerificationError> {
    let Type::Record(id) = ty else {
        return Err(bad());
    };
    program
        .records()
        .get(id.0)
        .and_then(|r| r.fields.get(index))
        .map(|f| f.ty)
        .ok_or_else(bad)
}
pub(super) fn list_element(program: &VerifiedProgram, ty: Type) -> Result<Type, VerificationError> {
    if safety::meta(program, ty).is_none_or(|m| m.role != TypeRole::List) {
        return Err(bad());
    }
    let Type::Variant(id) = ty else {
        return Err(bad());
    };
    let link = program.variants()[id.0]
        .cases
        .get(1)
        .and_then(|c| c.payload)
        .ok_or_else(bad)?;
    field(program, link, 0)
}
pub(super) fn set_element(program: &VerifiedProgram, ty: Type) -> Result<Type, VerificationError> {
    if safety::meta(program, ty).is_none_or(|m| m.role != TypeRole::Set) {
        return Err(bad());
    }
    list_element(program, field(program, ty, 0)?)
}
pub(super) fn dictionary_elements(
    program: &VerifiedProgram,
    ty: Type,
) -> Result<(Type, Type), VerificationError> {
    if safety::meta(program, ty).is_none_or(|m| m.role != TypeRole::Dictionary) {
        return Err(bad());
    }
    let pair = list_element(program, field(program, ty, 0)?)?;
    Ok((field(program, pair, 0)?, field(program, pair, 1)?))
}
fn structural(program: &VerifiedProgram, ty: Type) -> Result<Expected, VerificationError> {
    match safety::meta(program, ty).map(|m| m.role) {
        Some(TypeRole::List) => Ok(Expected::Structural(
            vec![list_element(program, ty)?],
            ContainerRule::List,
        )),
        Some(TypeRole::Set) => Ok(Expected::Structural(
            vec![set_element(program, ty)?],
            ContainerRule::Set,
        )),
        Some(TypeRole::Dictionary) => {
            let (key, value) = dictionary_elements(program, ty)?;
            Ok(Expected::Structural(
                vec![key, value],
                ContainerRule::Dictionary,
            ))
        }
        _ => Ok(Expected::Structural(
            safety::children(program, ty),
            match ty {
                Type::Record(_) => ContainerRule::Record,
                Type::Variant(_) => ContainerRule::Variant,
                _ => return Err(bad()),
            },
        )),
    }
}
fn selected(
    program: &VerifiedProgram,
    input: &ConceptInput,
    meta: &TypeMetadata,
    function: Option<FunctionId>,
    result: Type,
) -> Result<(), VerificationError> {
    let at = verify::span(program, meta.ty);
    let failure = || err(V::ConceptSelectedKeyMismatch).at(at);
    let nominal = meta.nominal.as_ref().ok_or_else(failure)?;
    let fact = input
        .source_concepts
        .iter()
        .find(|f| f.declaration == nominal.declaration)
        .ok_or_else(failure)?;
    let (substitution, original_result) = match &fact.comparison {
        SourceComparison::EqualityKey {
            substitution,
            result,
            ..
        }
        | SourceComparison::OrderedKey {
            substitution,
            result,
            ..
        } => (substitution, result),
        _ => return Err(failure()),
    };
    let actual = concrete_form(program, result.native_kind()).ok_or_else(failure)?;
    if !result_matches(program, original_result, &actual, &nominal.arguments) {
        return Err(failure());
    }
    // Availability is established by the complete obligation graph below. An
    // unavailable specialization retains its result facts without lowering a body.
    let Some(function) = function else {
        return Ok(());
    };
    let key = program.functions().get(function.0).ok_or_else(failure)?;
    let Some(FunctionOrigin::Source(origin)) = input.function_origins.get(function.0) else {
        return Err(failure());
    };
    if origin.declaration.kind != SymbolKind::Function
        || origin.derivation != SourceDerivation::Body
        || origin.declaration.module != nominal.declaration.module
        || key.effects != 0
        || key.parameters.len() != 1
        || key.parameters[0].ty != meta.ty
        || key.result_type != result
    {
        return Err(failure());
    }
    if origin.type_arguments.len() != nominal.arguments.len()
        || nominal
            .arguments
            .iter()
            .zip(substitution)
            .any(|(kind, position)| {
                origin
                    .type_arguments
                    .get(*position)
                    .is_none_or(|ty| ty.native_kind() != *kind)
            })
    {
        return Err(failure());
    }
    Ok(())
}
fn expected(
    program: &VerifiedProgram,
    input: &ConceptInput,
    ty: Type,
    capability: ComparisonCapability,
    safety: ConcreteSafety,
) -> Result<Expected, VerificationError> {
    let Some(meta) = safety::meta(program, ty) else {
        return Ok(
            if capability == ComparisonCapability::Equality
                || matches!(ty, Type::Int | Type::Number | Type::String)
            {
                Expected::Legacy
            } else {
                Expected::None
            },
        );
    };
    let comparison = &meta
        .semantics
        .as_ref()
        .expect("complete semantics")
        .comparison;
    let selected_key = match comparison {
        ComparisonSemantics::EqualityKey { function, result }
        | ComparisonSemantics::OrderedKey { function, result } => {
            selected(program, input, meta, *function, *result)?;
            Some((*function, *result))
        }
        _ => None,
    };
    if !safety.comparison_safe {
        return Ok(Expected::None);
    }
    Ok(match comparison {
        ComparisonSemantics::None => Expected::None,
        ComparisonSemantics::EqualityKey { .. } if capability == ComparisonCapability::Order => {
            Expected::None
        }
        ComparisonSemantics::EqualityKey { .. } | ComparisonSemantics::OrderedKey { .. } => {
            let (function, result) = selected_key.expect("selected");
            Expected::Selected(function, result)
        }
        ComparisonSemantics::Structural | ComparisonSemantics::ExistingBuiltin { .. } => {
            if capability == ComparisonCapability::Order {
                if crate::supports_order(ty, program.variants()) || safety::native_order(meta) {
                    Expected::Legacy
                } else {
                    Expected::None
                }
            } else if safety::native_leaf(meta) {
                Expected::Legacy
            } else {
                structural(program, ty)?
            }
        }
    })
}
fn edges(
    expected: &Expected,
    capability: ComparisonCapability,
    index: &Index,
) -> Result<Vec<usize>, VerificationError> {
    let types: &[Type] = match expected {
        Expected::Structural(children, _) => children,
        Expected::Selected(_, result) => std::slice::from_ref(result),
        _ => &[],
    };
    types
        .iter()
        .map(|ty| index.get(&(*ty, capability)).map(|id| id.0).ok_or_else(bad))
        .collect()
}
pub(super) fn acyclic_selected(
    graph: &[Vec<usize>],
    selected: &[bool],
) -> Result<(), VerificationError> {
    // Iterative Kosaraju traversal: structural recursion remains valid; a selected
    // edge within a strongly connected component is a recursive key definition.
    let mut reverse = vec![vec![]; graph.len()];
    for (from, edges) in graph.iter().enumerate() {
        for to in edges {
            reverse[*to].push(from);
        }
    }
    let mut seen = vec![false; graph.len()];
    let mut order = Vec::with_capacity(graph.len());
    for root in 0..graph.len() {
        if seen[root] {
            continue;
        }
        seen[root] = true;
        let mut stack = vec![(root, 0)];
        while let Some((node, next)) = stack.last_mut() {
            if *next == graph[*node].len() {
                order.push(*node);
                stack.pop();
                continue;
            }
            let child = graph[*node][*next];
            *next += 1;
            if !seen[child] {
                seen[child] = true;
                stack.push((child, 0));
            }
        }
    }
    let mut component = vec![usize::MAX; graph.len()];
    for root in order.into_iter().rev() {
        if component[root] != usize::MAX {
            continue;
        }
        component[root] = root;
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            for previous in &reverse[node] {
                if component[*previous] == usize::MAX {
                    component[*previous] = root;
                    stack.push(*previous);
                }
            }
        }
    }
    for (from, edges) in graph.iter().enumerate() {
        if selected[from] && edges.iter().any(|to| component[from] == component[*to]) {
            return Err(err(V::ConceptSelectedCycle));
        }
    }
    Ok(())
}
pub(super) fn verify(
    program: &VerifiedProgram,
    input: &ConceptInput,
    safety: &BTreeMap<Type, ConcreteSafety>,
) -> Result<(Index, Vec<bool>), VerificationError> {
    let types = safety::types(program);
    if input.comparison_plans.len() != types.len() * 2 {
        return Err(err(V::ConceptPlansIncomplete));
    }
    let mut index = Index::new();
    for (i, plan) in input.comparison_plans.iter().enumerate() {
        if !safety.contains_key(&plan.ty)
            || index
                .insert((plan.ty, plan.capability), PlanId(i))
                .is_some()
        {
            return Err(err(V::ConceptPlanDuplicate));
        }
    }
    for ty in &types {
        for capability in [ComparisonCapability::Equality, ComparisonCapability::Order] {
            if !index.contains_key(&(*ty, capability)) {
                return Err(err(V::ConceptPlansIncomplete));
            }
        }
    }
    let expected: Vec<_> = input
        .comparison_plans
        .iter()
        .map(|plan| expected(program, input, plan.ty, plan.capability, safety[&plan.ty]))
        .collect::<Result<_, _>>()?;
    let execution: Vec<_> = expected
        .iter()
        .zip(&input.comparison_plans)
        .map(|(e, plan)| edges(e, plan.capability, &index))
        .collect::<Result<_, _>>()?;
    let mut edge_count = execution.iter().map(Vec::len).sum::<usize>();
    if edge_count > crate::MAX_SEMANTIC_FACTS {
        return Err(err(V::ConceptBudgetExceeded));
    }
    let selected: Vec<_> = expected
        .iter()
        .map(|e| matches!(e, Expected::Selected(..)))
        .collect();
    // Explicit key bounds prove eligibility, independently of which children the
    // selected comparison actually evaluates. A scalar result can still carry
    // a recursive or unavailable generic obligation.
    let kinds: BTreeMap<_, _> = types.iter().map(|ty| (ty.native_kind(), *ty)).collect();
    let mut graph = execution.clone();
    for (i, plan) in input.comparison_plans.iter().enumerate() {
        if !selected[i] {
            continue;
        }
        let nominal = safety::meta(program, plan.ty)
            .and_then(|m| m.nominal.as_ref())
            .ok_or_else(bad)?;
        let original = input
            .source_concepts
            .iter()
            .find(|f| f.declaration == nominal.declaration)
            .ok_or_else(bad)?;
        let requirements = match &original.comparison {
            SourceComparison::EqualityKey { requirements, .. } => requirements,
            SourceComparison::OrderedKey { requirements, .. } => {
                if plan.capability == ComparisonCapability::Equality {
                    let Expected::Selected(_, result) = expected[i] else {
                        unreachable!()
                    };
                    edge_count = edge_count
                        .checked_add(1)
                        .filter(|count| *count <= crate::MAX_SEMANTIC_FACTS)
                        .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
                    graph[i].push(index[&(result, ComparisonCapability::Order)].0);
                }
                requirements
            }
            _ => return Err(bad()),
        };
        for requirement in requirements {
            edge_count = edge_count
                .checked_add(1)
                .filter(|count| *count <= crate::MAX_SEMANTIC_FACTS)
                .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
            let kind = nominal
                .arguments
                .get(requirement.argument)
                .ok_or_else(bad)?;
            let ty = kinds.get(kind).ok_or_else(bad)?;
            graph[i].push(index[&(*ty, requirement.capability)].0);
        }
    }
    acyclic_selected(&graph, &selected)?;
    let mut parents = vec![vec![]; graph.len()];
    for (from, edges) in graph.iter().enumerate() {
        for to in edges {
            parents[*to].push(from);
        }
    }
    let mut supported: Vec<_> = expected
        .iter()
        .map(|e| !matches!(e, Expected::None))
        .collect();
    let mut pending: VecDeque<_> = supported
        .iter()
        .enumerate()
        .filter_map(|(i, supported)| (!supported).then_some(i))
        .collect();
    while let Some(child) = pending.pop_front() {
        for parent in &parents[child] {
            if supported[*parent] {
                supported[*parent] = false;
                pending.push_back(*parent);
            }
        }
    }
    for (i, plan) in input.comparison_plans.iter().enumerate() {
        let valid = if !supported[i] {
            plan.kind == PlanKind::None
        } else {
            match (&expected[i], &plan.kind) {
                (Expected::Legacy, PlanKind::Legacy) => true,
                (
                    Expected::Structural(_, rule),
                    PlanKind::Structural {
                        children,
                        rule: actual,
                    },
                ) => {
                    *rule == *actual
                        && children
                            .iter()
                            .map(|id| id.0)
                            .eq(execution[i].iter().copied())
                }
                (
                    Expected::Selected(function, result),
                    PlanKind::SelectedKey {
                        function: actual,
                        result: actual_result,
                        result_plan,
                    },
                ) => {
                    *function == Some(*actual)
                        && result == actual_result
                        && execution[i] == [result_plan.0]
                }
                _ => false,
            }
        };
        if !valid {
            return Err(err(V::ConceptPlanInvalid).at(verify::span(program, plan.ty)));
        }
    }
    let mut needs_source: Vec<_> = selected
        .iter()
        .zip(&supported)
        .map(|(selected, supported)| *selected && *supported)
        .collect();
    let mut execution_parents = vec![vec![]; graph.len()];
    for (from, edges) in execution.iter().enumerate() {
        for to in edges {
            execution_parents[*to].push(from);
        }
    }
    let mut pending: VecDeque<_> = needs_source
        .iter()
        .enumerate()
        .filter_map(|(i, needed)| needed.then_some(i))
        .collect();
    while let Some(child) = pending.pop_front() {
        for parent in &execution_parents[child] {
            if supported[*parent] && !needs_source[*parent] {
                needs_source[*parent] = true;
                pending.push_back(*parent);
            }
        }
    }
    Ok((index, needs_source))
}
