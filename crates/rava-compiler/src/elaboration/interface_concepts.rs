//! Complete original concept contracts for internal package interface identity.
use super::*;
use crate::standard_intrinsics::Calls;
use rava_source::identity::InlineType;
use serde_json::{Value, json};

pub(crate) struct CheckedInterface {
    pub concepts: BTreeMap<String, InterfaceConcept>,
    pub rules: Vec<InterfaceRule>,
}
pub(crate) struct InterfaceRule {
    pub key: rava_source::identity::SymbolKey,
    pub subject: InlineType,
    pub fingerprint: String,
}

pub(crate) struct InterfaceConcept {
    pub sort_key: Vec<u8>,
    pub value: Value,
    /// Linked names used only while constructing the reachable internal closure.
    pub dependencies: BTreeSet<String>,
}

pub(crate) fn reference_failure(source: &str, message: &str, span: Span) -> Diagnostic {
    use rava_source::diagnostic::{Explanation, FactValue, Reason};
    let mut explanation = Explanation::new(Reason::MetadataReference);
    explanation.fact(
        FactValue::Source {
            name: source.into(),
            byte_offset: Some(span.range().start),
            byte_length: Some(span.range().len()),
        },
        Some(span),
    );
    explanation.fact(
        FactValue::Requirement {
            rule: "R068".into(),
            detail: message.into(),
        },
        Some(span),
    );
    issue("E_METADATA", "R068", message, span).explained(explanation)
}
fn failure(message: &str, span: Span) -> Diagnostic {
    reference_failure("checked declaration", message, span)
}
pub(crate) fn limit(name: &str, maximum: usize, observed: usize, span: Span) -> Diagnostic {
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
    issue(
        "E_METADATA",
        "R068",
        "The internal concept interface exceeds its checked limit.",
        span,
    )
    .explained(explanation)
}
fn type_budget(depth: usize, visited: usize, span: Span) -> Result<(), Diagnostic> {
    if depth >= MAX_TYPE_DEPTH {
        return Err(limit(
            "interface type depth",
            MAX_TYPE_DEPTH - 1,
            depth,
            span,
        ));
    }
    if visited > MAX_MATERIALIZED_TYPE_NODES {
        return Err(limit(
            "interface type nodes",
            MAX_MATERIALIZED_TYPE_NODES,
            visited,
            span,
        ));
    }
    Ok(())
}
fn encoded(value: &Value, name: &str, span: Span) -> Result<Vec<u8>, Diagnostic> {
    use crate::metadata::{CanonicalError, MAX_EXPORT_BYTES, canonical_json};
    match canonical_json(value, MAX_EXPORT_BYTES) {
        Ok(bytes) => Ok(bytes),
        Err(CanonicalError::Limit) => {
            // A count-only pass retains the actual byte requirement without
            // allocating the rejected encoded output.
            match rava_source::canonical::encoded_len(value, usize::MAX) {
                Ok(observed) if observed > MAX_EXPORT_BYTES => {
                    Err(limit(name, MAX_EXPORT_BYTES, observed, span))
                }
                _ => Err(failure(
                    "The interface value exceeds the canonical encoding depth or shape contract.",
                    span,
                )),
            }
        }
        Err(_) => Err(failure(
            "The interface value must satisfy the canonical JSON encoding contract.",
            span,
        )),
    }
}
fn add_bytes(total: &mut usize, additional: usize, span: Span) -> Result<(), Diagnostic> {
    let observed = total.saturating_add(additional);
    if observed > crate::metadata::MAX_EXPORT_BYTES {
        return Err(limit(
            "internal concept interface bytes",
            crate::metadata::MAX_EXPORT_BYTES,
            observed,
            span,
        ));
    }
    *total = observed;
    Ok(())
}

pub(crate) fn checked(
    module: ast::Module,
    calls: &Calls,
) -> Result<BTreeMap<String, InterfaceConcept>, Vec<Diagnostic>> {
    checked_inner(module, calls, None).map(|interface| interface.concepts)
}

pub(crate) fn checked_with_budget(
    module: ast::Module,
    calls: &Calls,
    budget: &mut crate::package::interface::admission::Budget,
) -> Result<CheckedInterface, Vec<Diagnostic>> {
    checked_inner(module, calls, Some(budget))
}

fn checked_inner(
    mut module: ast::Module,
    calls: &Calls,
    mut budget: Option<&mut crate::package::interface::admission::Budget>,
) -> Result<CheckedInterface, Vec<Diagnostic>> {
    let calls = constants::initializers(&mut module, calls)?;
    let mut checker = Checker::with_standard(&module, false, None, &calls).map_err(|e| vec![e])?;
    checker.assistance_enabled = false;
    checker.check_all().map_err(|e| vec![e])?;
    if !checker.holes.is_empty() {
        return Err(checker.hole_diagnostics(0));
    }
    if let Some(budget) = budget.as_deref_mut() {
        budget.synchronize_presentation().map_err(|e| vec![e])?;
    }
    let concepts = project_with_budget(&checker, budget.as_deref_mut()).map_err(|e| vec![e])?;
    let rules = if let Some(budget) = budget {
        project_rules(&checker, budget).map_err(|e| vec![e])?
    } else {
        Vec::new()
    };
    Ok(CheckedInterface { concepts, rules })
}

pub(crate) struct InterfaceConstant {
    pub key: rava_source::identity::SymbolKey,
    pub ty: InlineType,
}

#[cfg(test)]
pub(crate) fn checked_common(
    mut module: ast::Module,
    calls: &Calls,
    sources: &[crate::package::interface::common::CommonSource<'_>],
    budget: &mut crate::package::interface::admission::Budget,
) -> Result<crate::package::interface::common::CommonContracts, Vec<Diagnostic>> {
    let calls = constants::initializers(&mut module, calls)?;
    let mut checker = Checker::with_standard(&module, false, None, &calls).map_err(|e| vec![e])?;
    checker.assistance_enabled = false;
    checker.check_all().map_err(|e| vec![e])?;
    if !checker.holes.is_empty() {
        return Err(checker.hole_diagnostics(0));
    }
    project_common(&checker, &module, &calls, sources, budget)
}

pub(super) fn project_common(
    checker: &Checker<'_>,
    module: &ast::Module,
    calls: &Calls,
    sources: &[crate::package::interface::common::CommonSource<'_>],
    budget: &mut crate::package::interface::admission::Budget,
) -> Result<crate::package::interface::common::CommonContracts, Vec<Diagnostic>> {
    budget.synchronize_presentation().map_err(|e| vec![e])?;
    let before = budget.used();
    let concepts = project_with_budget(checker, Some(budget)).map_err(|e| vec![e])?;
    let rules = project_rules(checker, budget).map_err(|e| vec![e])?;
    let constants = project_constants(
        checker,
        budget,
        sources[0].source.span(0..0).expect("original source span"),
    )
    .map_err(|e| vec![e])?;
    let projection_bytes = budget.used() - before;
    let result = crate::package::interface::common::build(
        module, calls, sources, &concepts, &rules, &constants, budget,
    )
    .map_err(|e| vec![e])?;
    drop(constants);
    drop(rules);
    drop(concepts);
    budget.release(projection_bytes);
    Ok(result)
}

fn project_constants(
    checker: &Checker<'_>,
    budget: &mut crate::package::interface::admission::Budget,
    original_span: Span,
) -> Result<Vec<InterfaceConstant>, Diagnostic> {
    use rava_source::identity::SymbolKind;
    let count = checker
        .standard_intrinsics
        .symbols
        .iter()
        .filter(|((kind, _), origin)| *kind == SymbolKind::Constant && origin.public)
        .count();
    let mut result = budget.vector(count)?;
    let mut key_storage = 4096usize;
    for origin in checker
        .standard_intrinsics
        .declarations
        .values()
        .chain(checker.standard_intrinsics.symbols.values())
    {
        key_storage = key_storage.max(budget.measure(&origin.key)?.storage);
    }
    for ((kind, name), origin) in &checker.standard_intrinsics.symbols {
        if *kind != SymbolKind::Constant || !origin.public {
            continue;
        }
        let binding = checker.globals.get(name).ok_or_else(|| {
            failure(
                "The public constant needs its checked inferred type.",
                original_span,
            )
        })?;
        let cost = checker
            .solver
            .resolution_cost(&binding.ty, budget.remaining())
            .ok_or_else(|| {
                budget.failure(
                    budget
                        .used()
                        .saturating_add(budget.remaining())
                        .saturating_add(1),
                )
            })?;
        let nodes = cost / (1 + std::mem::size_of::<Ty>().div_ceil(8));
        let admitted = 65_536usize
            .saturating_add(cost.saturating_mul(64))
            .saturating_add(
                nodes.saturating_mul(key_storage.saturating_mul(4).saturating_add(8192)),
            )
            .saturating_add(key_storage.saturating_mul(4));
        budget.reserve(admitted)?;
        let ty = export::concept_result(checker, &binding.ty, &origin.key, &[], binding.span)?;
        let key = origin.key.clone();
        let retained = crate::package::interface::admission::measure(&ty, admitted)
            .map_err(|n| budget.failure(n))?
            .storage
            .saturating_add(
                crate::package::interface::admission::measure(&key, admitted)
                    .map_err(|n| budget.failure(n))?
                    .storage,
            );
        if retained > admitted {
            return Err(budget.failure(budget.used().saturating_add(retained - admitted)));
        }
        budget.release(admitted - retained);
        result.push(InterfaceConstant { key, ty });
    }
    result.sort_unstable_by(|a, b| a.key.cmp(&b.key));
    Ok(result)
}

/// Source interfaces retain every checked public rule, including predicates
/// that have no runtime evidence constructor in the executable program.
fn project_rules(
    checker: &Checker<'_>,
    budget: &mut crate::package::interface::admission::Budget,
) -> Result<Vec<InterfaceRule>, Diagnostic> {
    use rava_source::identity::SymbolKind;
    // Borrowed sorted rows avoid generating owned lookup keys during the walk.
    let before = budget.used();
    let mut origins = budget.vector(checker.standard_intrinsics.symbols.len())?;
    origins.extend(
        checker
            .standard_intrinsics
            .symbols
            .iter()
            .filter(|((kind, _), origin)| *kind == SymbolKind::Rule && origin.public)
            .map(|((_, name), origin)| (name.as_str(), origin)),
    );
    origins.sort_unstable_by_key(|(name, _)| *name);
    let origin_bytes = budget.used() - before;
    let count = checker
        .rules
        .keys()
        .filter(|name| {
            origins
                .binary_search_by_key(&name.as_str(), |(name, _)| *name)
                .is_ok()
        })
        .count();
    let mut result = budget.vector(count)?;
    let mut key_storage = 4096usize;
    for origin in checker
        .standard_intrinsics
        .declarations
        .values()
        .chain(checker.standard_intrinsics.symbols.values())
    {
        key_storage = key_storage.max(budget.measure(&origin.key)?.storage);
    }
    for (name, rule) in &checker.rules {
        let Ok(index) = origins.binary_search_by_key(&name.as_str(), |(name, _)| *name) else {
            continue;
        };
        let origin = origins[index].1;
        let cost = checker
            .solver
            .resolution_cost(&rule.subject, budget.remaining())
            .ok_or_else(|| {
                budget.failure(
                    budget
                        .used()
                        .saturating_add(budget.remaining())
                        .saturating_add(1),
                )
            })?;
        let nodes = cost / (1 + std::mem::size_of::<Ty>().div_ceil(8));
        let admitted = 65_536usize
            .saturating_add(cost.saturating_mul(64))
            .saturating_add(
                nodes.saturating_mul(key_storage.saturating_mul(4).saturating_add(8192)),
            )
            .saturating_add(key_storage.saturating_mul(4))
            .saturating_add(rule.fingerprint.len().saturating_mul(2));
        budget.reserve(admitted)?;
        let subject = export::concept_result(
            checker,
            &rule.subject,
            &origin.key,
            &[],
            rule.declaration.span,
        )?;
        let key = origin.key.clone();
        let fingerprint = rule.fingerprint.clone();
        let retained = crate::package::interface::admission::measure(&subject, admitted)
            .map_err(|n| budget.failure(n))?
            .storage
            .saturating_add(
                crate::package::interface::admission::measure(&key, admitted)
                    .map_err(|n| budget.failure(n))?
                    .storage,
            )
            .saturating_add(fingerprint.capacity());
        if retained > admitted {
            return Err(budget.failure(budget.used().saturating_add(retained - admitted)));
        }
        budget.release(admitted - retained);
        result.push(InterfaceRule {
            key,
            subject,
            fingerprint,
        });
    }
    result.sort_unstable_by(|a, b| a.key.cmp(&b.key));
    drop(origins);
    budget.release(origin_bytes);
    Ok(result)
}

fn referenced(
    checker: &Checker<'_>,
    ty: &Ty,
    dependencies: &mut BTreeSet<String>,
    span: Span,
) -> Result<(), Diagnostic> {
    let resolved = checker.solver.resolve_checked(ty, span)?;
    let mut pending = vec![(&resolved, 0)];
    let mut visited = 0usize;
    while let Some((ty, depth)) = pending.pop() {
        visited += 1;
        type_budget(depth, visited, span)?;
        match ty {
            Ty::Named(name, arguments) => {
                if checker.checked_concept(name).is_some() {
                    dependencies.insert(name.clone());
                }
                pending.extend(arguments.iter().map(|t| (t, depth + 1)));
            }
            Ty::Function(parameters, result, _) => {
                pending.extend(parameters.iter().map(|(_, t)| (t, depth + 1)));
                pending.push((result, depth + 1));
            }
            _ => {}
        }
    }
    Ok(())
}

fn canonical_signature(
    checker: &Checker<'_>,
    selected: &concepts::CheckedSelection,
    dependencies: &mut BTreeSet<String>,
) -> Result<Value, Diagnostic> {
    let signature = checker.checked_signature(selected.function_index)?;
    let form = |ty| {
        export::concept_result(
            checker,
            ty,
            &selected.function,
            &signature.rigids,
            selected.key_span,
        )
    };
    let generics = signature.rigids.iter().enumerate().map(|(ordinal, id)| {
        let mut constraints = signature.constraints.iter().filter_map(|(ty, requirement)| {
            if !matches!(ty, Ty::Rigid { id: actual, .. } if actual == id) { return None; }
            match requirement {
                Requirement::Equality => Some("equality"),
                Requirement::Order => Some("order"),
                _ => None,
            }
        }).collect::<Vec<_>>();
        constraints.sort_unstable();
        constraints.dedup();
        json!({"type":InlineType::Parameter { owner: selected.function.clone(), ordinal }, "constraints":constraints})
    }).collect::<Vec<_>>();
    let parameters = signature
        .parameters
        .iter()
        .map(|(label, ty)| {
            referenced(checker, ty, dependencies, selected.key_span)?;
            Ok(json!({"label":label,"type":form(ty)?}))
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    referenced(checker, &signature.result, dependencies, selected.key_span)?;
    let mut effects = effect_strings(signature.effects);
    effects.sort();
    Ok(
        json!({"generics":generics,"parameters":parameters,"result":form(&signature.result)?,"effects":effects}),
    )
}

#[cfg(test)]
fn project(checker: &Checker<'_>) -> Result<BTreeMap<String, InterfaceConcept>, Diagnostic> {
    project_with_budget(checker, None)
}

fn project_with_budget(
    checker: &Checker<'_>,
    mut budget: Option<&mut crate::package::interface::admission::Budget>,
) -> Result<BTreeMap<String, InterfaceConcept>, Diagnostic> {
    use concepts::{CheckedComparison, CheckedMembers, Construction, MemberAccess, Representation};
    let mut result = BTreeMap::new();
    let mut bytes = 0usize;
    let key_storage = if let Some(budget) = budget.as_deref() {
        let mut largest = 4096usize;
        for origin in checker
            .standard_intrinsics
            .declarations
            .values()
            .chain(checker.standard_intrinsics.symbols.values())
        {
            largest = largest.max(budget.measure(&origin.key)?.storage);
        }
        largest
    } else {
        0
    };
    for (name, concept) in &checker.concepts {
        let admitted = if let Some(budget) = budget.as_deref_mut() {
            let cost = output_bound(checker, name, concept, key_storage, budget)?;
            budget.reserve(cost)?;
            cost
        } else {
            0
        };
        let mut dependencies = BTreeSet::new();
        let form = |ty| {
            export::concept_result(
                checker,
                ty,
                &concept.declaration,
                &concept.parameters,
                concept.declaration_span,
            )
        };
        let members = match &concept.members {
            CheckedMembers::Record(fields) => {
                let fields = fields.iter().map(|field| {
                    referenced(checker, &field.ty, &mut dependencies, field.source)?;
                    Ok(json!({"name":field.name,"type":form(&field.ty)?,"access":match field.access { MemberAccess::Public=>"public", MemberAccess::Owner=>"owner" }}))
                }).collect::<Result<Vec<_>, Diagnostic>>()?;
                json!({"kind":"record","fields":fields})
            }
            CheckedMembers::Variant(cases) => {
                let cases = cases
                    .iter()
                    .map(|(name, payload, span)| {
                        if let Some(ty) = payload {
                            referenced(checker, ty, &mut dependencies, *span)?;
                        }
                        Ok(json!({"name":name,"payload":payload.as_ref().map(form).transpose()?}))
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                json!({"kind":"variant","cases":cases})
            }
        };
        let comparison = match &concept.comparison {
            CheckedComparison::None => json!({"kind":"none"}),
            CheckedComparison::Structural => json!({"kind":"structural"}),
            CheckedComparison::Selected(selected) => {
                let mut substitution = vec![usize::MAX; concept.parameters.len()];
                for (function_ordinal, owner_ordinal) in
                    selected.generic_to_owner.iter().enumerate()
                {
                    let slot = substitution.get_mut(*owner_ordinal).ok_or_else(|| {
                        failure(
                            "The checked key substitution is incomplete.",
                            selected.key_span,
                        )
                    })?;
                    if *slot != usize::MAX {
                        return Err(failure(
                            "The checked key substitution repeats a type parameter.",
                            selected.key_span,
                        ));
                    }
                    *slot = function_ordinal;
                }
                if substitution.contains(&usize::MAX) {
                    return Err(failure(
                        "The checked key substitution is incomplete.",
                        selected.key_span,
                    ));
                }
                json!({"kind":match selected.capability { ast::ComparisonCapability::Equality=>"equality_key", ast::ComparisonCapability::Order=>"ordered_key" },
                    "function":selected.function,"substitution":substitution,"signature":canonical_signature(checker,selected,&mut dependencies)?})
            }
        };
        let owner_ty = Ty::Named(
            name.clone(),
            concept
                .parameters
                .iter()
                .map(|id| checker.rigid(*id))
                .collect(),
        );
        let public = checker
            .standard_intrinsics
            .declarations
            .get(name)
            .ok_or_else(|| {
                failure(
                    "The original type identity is unavailable.",
                    concept.declaration_span,
                )
            })?
            .public;
        let construction = if !public || concept.construction == Construction::Owner {
            "owner"
        } else {
            "public"
        };
        let value = json!({
            "declaration":concept.declaration,
            "representation":match concept.representation { Representation::Ordinary=>"ordinary",Representation::Closed=>"closed" },
            "construction":construction,
            "members":members,"comparison":comparison,
            "safety":export::concept_safety(checker,&owner_ty,concept.declaration_span)?,
        });
        let bytes_for_value = encoded(
            &value,
            "internal concept interface bytes",
            concept.declaration_span,
        )?;
        add_bytes(&mut bytes, bytes_for_value.len(), concept.declaration_span)?;
        let sort_key = encoded(
            &serde_json::to_value(&concept.declaration).expect("SymbolKey serializes"),
            "original type identity bytes",
            concept.declaration_span,
        )?;
        drop(bytes_for_value);
        drop(members);
        drop(comparison);
        drop(owner_ty);
        if let Some(budget) = budget.as_deref_mut() {
            use crate::package::interface::admission::measure;
            let retained = measure(&value, admitted)
                .map_err(|n| budget.failure(n))?
                .storage
                .saturating_add(
                    measure(&dependencies, admitted)
                        .map_err(|n| budget.failure(n))?
                        .storage,
                )
                .saturating_add(sort_key.capacity())
                .saturating_add(name.len())
                .saturating_add(1024);
            if retained > admitted {
                return Err(budget.failure(budget.used().saturating_add(retained - admitted)));
            }
            budget.release(admitted - retained);
        }
        result.insert(
            name.clone(),
            InterfaceConcept {
                sort_key,
                value,
                dependencies,
            },
        );
    }
    Ok(result)
}

/// Bound every transient owned type and JSON copy before projecting a concept.
/// Solver resolution is counted by borrowing; identities use the largest admitted
/// declaration record. Each materialized type node may carry that identity plus
/// its JSON object/array containers. The factor covers the form, enclosing Value,
/// canonical encoding and nested json! projection while those objects coexist.
fn output_bound(
    checker: &Checker<'_>,
    name: &str,
    concept: &concepts::CheckedConcept,
    key_storage: usize,
    budget: &crate::package::interface::admission::Budget,
) -> Result<usize, Diagnostic> {
    use concepts::{CheckedComparison, CheckedMembers};
    let mut bytes = 65_536usize
        .saturating_add(key_storage.saturating_mul(8))
        .saturating_add(name.len().saturating_mul(8))
        .saturating_add(
            concept
                .parameters
                .len()
                .saturating_mul(key_storage.saturating_add(1024)),
        );
    let mut ty = |ty: &Ty| -> Result<(), Diagnostic> {
        let cost = checker
            .solver
            .resolution_cost(ty, budget.remaining())
            .ok_or_else(|| {
                budget.failure(
                    budget
                        .used()
                        .saturating_add(budget.remaining())
                        .saturating_add(1),
                )
            })?;
        let nodes = cost / (1 + std::mem::size_of::<Ty>().div_ceil(8));
        bytes = bytes
            .saturating_add(cost.saturating_mul(64))
            .saturating_add(
                nodes.saturating_mul(key_storage.saturating_mul(4).saturating_add(8192)),
            );
        Ok(())
    };
    match &concept.members {
        CheckedMembers::Record(fields) => {
            for field in fields {
                ty(&field.ty)?;
            }
        }
        CheckedMembers::Variant(cases) => {
            for (_, payload, _) in cases {
                if let Some(payload) = payload {
                    ty(payload)?;
                }
            }
        }
    }
    if let CheckedComparison::Selected(selected) = &concept.comparison {
        let signature = checker.checked_signature(selected.function_index)?;
        for (_, parameter) in &signature.parameters {
            ty(parameter)?;
        }
        ty(&signature.result)?;
        bytes = bytes
            .saturating_add(
                signature
                    .parameters
                    .iter()
                    .map(|(label, _)| label.len().saturating_mul(16))
                    .sum::<usize>(),
            )
            .saturating_add(
                signature
                    .rigids
                    .len()
                    .saturating_mul(key_storage.saturating_mul(4).saturating_add(8192)),
            )
            .saturating_add(signature.constraints.len().saturating_mul(1024));
    }
    let text = match &concept.members {
        CheckedMembers::Record(fields) => fields
            .iter()
            .map(|f| f.name.len().saturating_add(1024))
            .sum::<usize>(),
        CheckedMembers::Variant(cases) => cases
            .iter()
            .map(|(name, _, _)| name.len().saturating_add(1024))
            .sum::<usize>(),
    };
    Ok(bytes.saturating_add(text.saturating_mul(8)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::{
        SourceLimit, SourceStore,
        diagnostic::{FactValue, Reason},
    };
    fn source() -> std::sync::Arc<rava_source::SourceSnapshot> {
        SourceStore::default()
            .add(
                "concept.rava",
                "# é\r\ntype Token has\r\n  value of Int\r\n".as_bytes(),
                SourceLimit::default(),
            )
            .unwrap()
    }
    fn assert_reason(error: &Diagnostic, reason: Reason, at: Span) {
        assert_eq!(error.labels[0].span, at);
        let explanation = error.explanation.as_ref().unwrap();
        assert_eq!(explanation.reason, reason);
        explanation.validate().unwrap();
        assert!(explanation.facts.iter().all(|fact| fact.origin == Some(at)));
    }
    #[test]
    fn internal_interface_limits_preserve_exact_counters_and_original_bytes() {
        let source = source();
        let at = source.span(11..16).unwrap();
        type_budget(MAX_TYPE_DEPTH - 1, MAX_MATERIALIZED_TYPE_NODES, at).unwrap();
        for (error, name, maximum, observed) in [
            (
                type_budget(MAX_TYPE_DEPTH, 1, at).unwrap_err(),
                "interface type depth",
                MAX_TYPE_DEPTH - 1,
                MAX_TYPE_DEPTH,
            ),
            (
                type_budget(0, MAX_MATERIALIZED_TYPE_NODES + 1, at).unwrap_err(),
                "interface type nodes",
                MAX_MATERIALIZED_TYPE_NODES,
                MAX_MATERIALIZED_TYPE_NODES + 1,
            ),
        ] {
            assert_reason(&error, Reason::MetadataLimit, at);
            assert!(
                error
                    .explanation
                    .unwrap()
                    .facts
                    .iter()
                    .any(|fact| matches!(&fact.value,
                FactValue::Budget { name: actual, maximum: Some(m), observed: Some(o) }
                    if actual == name && *m == maximum as u64 && *o == observed as u64))
            );
        }
        let mut total = crate::metadata::MAX_EXPORT_BYTES - 2;
        add_bytes(&mut total, 2, at).unwrap();
        let error = add_bytes(&mut total, 7, at).unwrap_err();
        assert_reason(&error, Reason::MetadataLimit, at);
        assert_eq!(total, crate::metadata::MAX_EXPORT_BYTES);
        assert!(error.explanation.unwrap().facts.iter().any(|fact| matches!(&fact.value,
            FactValue::Budget { observed: Some(o), .. } if *o == crate::metadata::MAX_EXPORT_BYTES as u64 + 7)));
    }
    #[test]
    fn canonical_interface_errors_retain_true_size_and_shape_requirements() {
        let source = source();
        let at = source.span(11..16).unwrap();
        let value = json!("x".repeat(crate::metadata::MAX_EXPORT_BYTES));
        let error = encoded(&value, "internal concept interface bytes", at).unwrap_err();
        assert_reason(&error, Reason::MetadataLimit, at);
        assert!(error.explanation.unwrap().facts.iter().any(|fact| matches!(&fact.value,
            FactValue::Budget { observed: Some(o), .. } if *o == crate::metadata::MAX_EXPORT_BYTES as u64 + 3)));
        let invalid = json!({"é": 1});
        assert_reason(
            &encoded(&invalid, "internal concept interface bytes", at).unwrap_err(),
            Reason::MetadataReference,
            at,
        );
    }
    fn inspect(text: &str, test: impl FnOnce(&mut Checker<'_>)) {
        let source = SourceStore::default()
            .add("concept.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let package = crate::package::Package::standalone_with_context(
            source,
            &crate::standard::StandardContext::capture(),
        )
        .unwrap();
        let (module, calls) = package.linked_with_standard(true, None).unwrap();
        let mut checker = Checker::with_standard(&module, false, None, &calls).unwrap();
        checker.check_all().unwrap();
        test(&mut checker);
    }
    #[test]
    fn internal_interface_missing_identity_is_anchored_to_its_original_declaration() {
        inspect("public type Token has\n  value of Int\n", |checker| {
            let (name, at) = checker
                .concepts
                .iter()
                .find(|(_, c)| c.declaration.name == ["Token"])
                .map(|(n, c)| (n.clone(), c.declaration_span))
                .unwrap();
            checker.standard_intrinsics.declarations.remove(&name);
            let error = match project(checker) {
                Ok(_) => panic!("expected identity failure"),
                Err(error) => error,
            };
            assert_reason(&error, Reason::MetadataReference, at);
            assert!(error.message.contains("original type identity"));
        });
    }
    #[test]
    fn concept_projection_admits_the_complete_peak_before_owned_output() {
        use crate::package::interface::admission::{Budget, MAXIMUM};
        let mut text = String::from("public type Wide has\n");
        for i in 0..64 {
            text.push_str(&format!(
                "  {}field{i} of Int\n",
                if i == 0 { "" } else { "and " }
            ));
        }
        text.push_str("public closed type Token with any T has\n  value of T\n  supports equality using function key\ndef key with any T(from token of Token of (T)) ret Int =\n  return 1\n");
        inspect(&text, |checker| {
            let at = checker.concepts.values().next().unwrap().declaration_span;
            let mut full = Budget::new(MAXIMUM, at);
            let expected = project_with_budget(checker, Some(&mut full)).unwrap();
            let peak = full.peak();
            assert!(peak > full.used(), "temporary projections coexist at peak");
            assert_eq!(expected.len(), 2);

            let mut exact = Budget::new(peak, at);
            let repeated = project_with_budget(checker, Some(&mut exact)).unwrap();
            assert_eq!(exact.peak(), peak);
            assert_eq!(exact.used(), full.used());
            for (name, concept) in &expected {
                let actual = &repeated[name];
                assert_eq!(concept.value, actual.value);
                assert_eq!(concept.sort_key, actual.sort_key);
                assert_eq!(concept.dependencies, actual.dependencies);
            }

            let mut short = Budget::new(peak - 1, at);
            let error = match project_with_budget(checker, Some(&mut short)) {
                Ok(_) => panic!("one-byte-short peak must reject before projection"),
                Err(error) => error,
            };
            assert_reason(&error, Reason::MetadataLimit, at);
            assert!(short.used() < peak - 1);
        });
    }
    #[test]
    fn internal_interface_invalid_key_substitution_retains_the_original_key_span() {
        inspect(
            "public closed type Token with any T has\n  value of T\n  supports equality using function key\ndef key with any T(from token of Token of (T)) ret Int =\n  return 1\n",
            |checker| {
                let concept = checker
                    .concepts
                    .values_mut()
                    .find(|c| c.declaration.name == ["Token"])
                    .unwrap();
                let concepts::CheckedComparison::Selected(selected) = &mut concept.comparison
                else {
                    panic!("selected key")
                };
                let at = selected.key_span;
                selected.generic_to_owner.clear();
                let error = match project(checker) {
                    Ok(_) => panic!("expected substitution failure"),
                    Err(error) => error,
                };
                assert_reason(&error, Reason::MetadataReference, at);
                assert!(error.message.contains("substitution is incomplete"));
            },
        );
    }
}
