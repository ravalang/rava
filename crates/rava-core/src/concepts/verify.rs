use super::*;
use crate::{MAX_SEMANTIC_FACTS, TypeRole};
use rava_source::{
    Span,
    identity::{ModuleIdentity, SymbolKind},
};
use std::collections::BTreeSet;

pub(super) fn span(program: &VerifiedProgram, ty: Type) -> Span {
    match ty {
        Type::Record(id) => program.records()[id.0].span,
        Type::Variant(id) => program.variants()[id.0].span,
        _ => program.sources()[0].span(0..0).expect("retained source"),
    }
}
fn reserve(bytes: &mut usize, amount: usize) -> Result<(), VerificationError> {
    *bytes = bytes
        .checked_add(amount)
        .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
    if *bytes > MAX_CONCEPT_METADATA_BYTES {
        return Err(err(V::ConceptBudgetExceeded).budget(
            "concept metadata bytes",
            MAX_CONCEPT_METADATA_BYTES,
            *bytes,
        ));
    }
    Ok(())
}
fn preflight(program: &VerifiedProgram, input: &ConceptInput) -> Result<(), VerificationError> {
    if input.function_origins.len() != program.functions().len() {
        return Err(err(V::ConceptFunctionOriginsIncomplete));
    }
    let mut count = input
        .function_origins
        .len()
        .checked_add(input.comparison_plans.len())
        .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
    let mut bytes = input.ownership.metadata_bytes();
    for fact in &input.source_concepts {
        count = count
            .checked_add(1 + fact.members.len())
            .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
        reserve(&mut bytes, std::mem::size_of::<SourceConcept>() + 64)?;
        reserve(
            &mut bytes,
            fact.declaration
                .field_bytes(16_384)
                .map_err(|_| err(V::ConceptBudgetExceeded))?,
        )?;
        for member in &fact.members {
            reserve(
                &mut bytes,
                member.name.len() + std::mem::size_of::<SourceMember>(),
            )?;
        }
        if let SourceComparison::EqualityKey {
            function,
            result,
            substitution,
            requirements,
        }
        | SourceComparison::OrderedKey {
            function,
            result,
            substitution,
            requirements,
        } = &fact.comparison
        {
            reserve(
                &mut bytes,
                result
                    .encoded_len(65_536)
                    .map_err(|_| err(V::ConceptBudgetExceeded))?,
            )?;
            count = count
                .checked_add(requirements.len())
                .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
            reserve(
                &mut bytes,
                requirements
                    .len()
                    .checked_mul(std::mem::size_of::<SourceRequirement>())
                    .ok_or_else(|| err(V::ConceptBudgetExceeded))?,
            )?;
            reserve(
                &mut bytes,
                function
                    .field_bytes(16_384)
                    .map_err(|_| err(V::ConceptBudgetExceeded))?,
            )?;
            reserve(
                &mut bytes,
                substitution
                    .len()
                    .checked_mul(std::mem::size_of::<usize>())
                    .ok_or_else(|| err(V::ConceptBudgetExceeded))?,
            )?;
        }
    }
    for origin in &input.function_origins {
        reserve(&mut bytes, std::mem::size_of::<FunctionOrigin>())?;
        match origin {
            FunctionOrigin::Source(source) => {
                reserve(
                    &mut bytes,
                    source
                        .declaration
                        .field_bytes(16_384)
                        .map_err(|_| err(V::ConceptBudgetExceeded))?,
                )?;
                reserve(
                    &mut bytes,
                    source
                        .type_arguments
                        .len()
                        .checked_mul(std::mem::size_of::<Type>())
                        .ok_or_else(|| err(V::ConceptBudgetExceeded))?,
                )?;
                reserve(&mut bytes, source.source.content_digest.len())?;
            }
            FunctionOrigin::Generated {
                recipe: GeneratedRecipe::Comparison(recipe),
            } => {
                let length = recipe
                    .types
                    .len()
                    .checked_add(recipe.plans.len())
                    .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
                count = count
                    .checked_add(length)
                    .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
                reserve(
                    &mut bytes,
                    recipe
                        .types
                        .len()
                        .checked_mul(std::mem::size_of::<Type>())
                        .ok_or_else(|| err(V::ConceptBudgetExceeded))?,
                )?;
                reserve(
                    &mut bytes,
                    recipe
                        .plans
                        .len()
                        .checked_mul(std::mem::size_of::<PlanId>())
                        .ok_or_else(|| err(V::ConceptBudgetExceeded))?,
                )?;
            }
            FunctionOrigin::Generated {
                recipe: GeneratedRecipe::ExistingLowering(recipe),
            } => {
                let length = recipe
                    .types
                    .len()
                    .checked_add(recipe.targets.len())
                    .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
                count = count
                    .checked_add(length)
                    .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
                reserve(
                    &mut bytes,
                    recipe
                        .types
                        .len()
                        .checked_mul(std::mem::size_of::<Type>())
                        .ok_or_else(|| err(V::ConceptBudgetExceeded))?,
                )?;
                reserve(
                    &mut bytes,
                    recipe
                        .targets
                        .len()
                        .checked_mul(std::mem::size_of::<FunctionId>())
                        .ok_or_else(|| err(V::ConceptBudgetExceeded))?,
                )?;
                match &recipe.kind {
                    LoweringKind::Prelude { operation } => reserve(&mut bytes, operation.len())?,
                    LoweringKind::RuleCheck {
                        rule,
                        fingerprint,
                        label,
                        ..
                    } => {
                        reserve(
                            &mut bytes,
                            rule.field_bytes(16_384)
                                .map_err(|_| err(V::ConceptBudgetExceeded))?,
                        )?;
                        reserve(&mut bytes, fingerprint.len())?;
                        reserve(&mut bytes, label.len())?;
                    }
                    LoweringKind::ClosureConstruct { .. } | LoweringKind::ClosureDispatch => {}
                }
            }
        }
    }
    for plan in &input.comparison_plans {
        reserve(&mut bytes, std::mem::size_of::<ComparisonPlan>() + 64)?;
        if let PlanKind::Structural { children, .. } = &plan.kind {
            count = count
                .checked_add(children.len())
                .ok_or_else(|| err(V::ConceptBudgetExceeded))?;
            reserve(
                &mut bytes,
                children
                    .len()
                    .checked_mul(std::mem::size_of::<PlanId>())
                    .ok_or_else(|| err(V::ConceptBudgetExceeded))?,
            )?;
        }
    }
    for meta in program.metadata() {
        let semantics = meta
            .semantics
            .as_ref()
            .ok_or_else(|| err(V::ConceptSemanticRowsIncomplete).at(span(program, meta.ty)))?;
        reserve(&mut bytes, std::mem::size_of::<TypeSemantics>() + 64)?;
        if let RepresentationAccess::Ordinary { fields } = &semantics.access {
            reserve(&mut bytes, fields.len())?;
        }
        if let ComparisonSemantics::ExistingBuiltin { contract } = &semantics.comparison {
            reserve(
                &mut bytes,
                contract
                    .field_bytes(16_384)
                    .map_err(|_| err(V::ConceptBudgetExceeded))?,
            )?;
        }
    }
    if count > MAX_SEMANTIC_FACTS {
        return Err(err(V::ConceptBudgetExceeded).budget(
            "concept facts and edges",
            MAX_SEMANTIC_FACTS,
            count,
        ));
    }
    Ok(())
}
fn source_type(
    program: &VerifiedProgram,
    input: &ConceptInput,
    facts: &BTreeMap<SymbolKey, SourceConcept>,
    meta: &TypeMetadata,
) -> Result<(), VerificationError> {
    let at = span(program, meta.ty);
    let nominal = meta
        .nominal
        .as_ref()
        .ok_or_else(|| err(V::ConceptSourceTypeMissing).at(at))?;
    let declaration = input
        .ownership
        .declaration(&nominal.declaration)
        .ok_or_else(|| err(V::ConceptSourceTypeMissing).at(at))?;
    let original = facts
        .get(&nominal.declaration)
        .ok_or_else(|| err(V::ConceptSourceTypeMissing).at(at))?;
    if original.public != nominal.public || original.type_parameters != nominal.arguments.len() {
        return Err(err(V::ConceptSourceTypeMismatch).at(at));
    }
    let expected = match meta.ty {
        Type::Record(_) => SymbolKind::Record,
        Type::Variant(_) => SymbolKind::Variant,
        _ => unreachable!(),
    };
    if declaration.kind() != expected || at != declaration.declaration_span() {
        return Err(err(V::ConceptSourceTypeMismatch).at(at));
    }
    let fields: Vec<_> = match meta.ty {
        Type::Record(id) => program.records()[id.0]
            .fields
            .iter()
            .map(|f| (&f.name, f.span, SymbolKind::Field))
            .collect(),
        Type::Variant(id) => program.variants()[id.0]
            .cases
            .iter()
            .map(|c| (&c.name, c.span, SymbolKind::Case))
            .collect(),
        _ => unreachable!(),
    };
    if fields.len() != original.members.len()
        || fields
            .iter()
            .zip(&original.members)
            .any(|((name, _, _), member)| **name != member.name)
    {
        return Err(err(V::ConceptSourceTypeMismatch).at(at));
    }
    for (name, at, kind) in fields {
        let key = SymbolKey {
            module: nominal.declaration.module.clone(),
            kind,
            name: vec![nominal.declaration.name[0].clone(), name.clone()],
        };
        let field = input
            .ownership
            .declaration(&key)
            .ok_or_else(|| err(V::ConceptSourceTypeMismatch).at(at))?;
        let full = field.declaration_span().range();
        if field.snapshot().slice(at).is_err()
            || at.range().is_empty()
            || at.range().start < full.start
            || at.range().end > full.end
        {
            return Err(err(V::ConceptSourceTypeMismatch).at(at));
        }
    }
    let actual = meta.semantics.as_ref().expect("preflight");
    let access = match original.representation {
        SourceRepresentation::Closed => RepresentationAccess::Closed,
        SourceRepresentation::Ordinary => RepresentationAccess::Ordinary {
            fields: if expected == SymbolKind::Record {
                original.members.iter().map(|f| f.access).collect()
            } else {
                vec![]
            },
        },
    };
    let comparison = match (&original.comparison, &actual.comparison) {
        (SourceComparison::None, ComparisonSemantics::None)
        | (SourceComparison::Structural, ComparisonSemantics::Structural) => true,
        (
            SourceComparison::EqualityKey { function: key, .. },
            ComparisonSemantics::EqualityKey { function, .. },
        )
        | (
            SourceComparison::OrderedKey { function: key, .. },
            ComparisonSemantics::OrderedKey { function, .. },
        ) => {
            function.is_none_or(|function| matches!(input.function_origins.get(function.0), Some(FunctionOrigin::Source(origin)) if &origin.declaration == key))
        }
        _ => false,
    };
    if actual.access != access || !comparison {
        return Err(err(V::ConceptSourceTypeMismatch).at(at));
    }
    Ok(())
}
fn semantics(
    program: &VerifiedProgram,
    input: &ConceptInput,
    facts: &BTreeMap<SymbolKey, SourceConcept>,
    meta: &TypeMetadata,
) -> Result<(), VerificationError> {
    let at = span(program, meta.ty);
    let value = meta.semantics.as_ref().expect("preflight");
    let source = meta.nominal.as_ref().is_some_and(|n| {
        !matches!(n.declaration.module, ModuleIdentity::Core { .. }) && !meta.role.is_carrier()
    });
    if source {
        source_type(program, input, facts, meta)?;
    }
    if closure_environment(program, meta) {
        if value.access != RepresentationAccess::RuntimeOnly
            || value.construction != Construction::RuntimeOnly
            || value.comparison != ComparisonSemantics::None
        {
            return Err(err(V::ConceptCatalogIdentityInvalid).at(at));
        }
    } else {
        if !safety::checked_form(meta) {
            return Err(err(V::ConceptCatalogIdentityInvalid).at(at));
        }
        crate::validate_runtime_type_form(program, meta.ty.native_kind()).map_err(|e| e.at(at))?;
        if !source {
            let fields = match meta.ty {
                Type::Record(id) => program.records()[id.0].fields.len(),
                _ => 0,
            };
            super::catalog::verify(meta, fields).map_err(|e| e.at(at))?;
        }
    }
    match &value.access {
        RepresentationAccess::Ordinary { fields } => {
            let size = match meta.ty {
                Type::Record(id) => program.records()[id.0].fields.len(),
                _ => 0,
            };
            if fields.len() != size {
                return Err(err(V::ConceptMemberAccessMismatch).at(at));
            }
            if source {
                let expected = if fields.contains(&MemberAccess::Owner)
                    || meta.nominal.as_ref().is_some_and(|n| !n.public)
                {
                    Construction::Owner
                } else {
                    Construction::Public
                };
                if value.construction != expected
                    || value.comparison != ComparisonSemantics::Structural
                {
                    return Err(err(V::ConceptMemberAccessMismatch).at(at));
                }
            }
        }
        RepresentationAccess::Closed => {
            if !source
                || value.construction != Construction::Owner
                || matches!(
                    value.comparison,
                    ComparisonSemantics::Structural | ComparisonSemantics::ExistingBuiltin { .. }
                )
            {
                return Err(err(V::ConceptMemberAccessMismatch).at(at));
            }
        }
        RepresentationAccess::RuntimeOnly => {
            if source || value.construction != Construction::RuntimeOnly {
                return Err(err(V::ConceptMemberAccessMismatch).at(at));
            }
        }
    }
    if (matches!(meta.role, TypeRole::RuntimeOpaque | TypeRole::Json) || meta.role.is_carrier())
        && (value.access != RepresentationAccess::RuntimeOnly
            || value.construction != Construction::RuntimeOnly)
    {
        return Err(err(V::ConceptCatalogIdentityInvalid).at(at));
    }
    if let ComparisonSemantics::ExistingBuiltin { contract } = &value.comparison
        && (safety::builtin(meta).is_none()
            || meta
                .nominal
                .as_ref()
                .is_none_or(|n| &n.declaration != contract))
    {
        return Err(err(V::ConceptCatalogIdentityInvalid).at(at));
    }
    if !source
        && matches!(
            value.comparison,
            ComparisonSemantics::EqualityKey { .. } | ComparisonSemantics::OrderedKey { .. }
        )
    {
        return Err(err(V::ConceptSelectedKeyMismatch).at(at));
    }
    Ok(())
}
fn closure_environment(program: &VerifiedProgram, meta: &TypeMetadata) -> bool {
    let Type::Record(id) = meta.ty else {
        return false;
    };
    meta.role == TypeRole::Nominal && meta.nominal.is_none() && meta.form.is_none()
        && program.records()[id.0].fields.iter().enumerate().all(|(i, f)| f.name == format!("capture{i}"))
        && program.metadata().iter().any(|owner| owner.role == TypeRole::Function
            && matches!(owner.ty, Type::Variant(id) if program.variants()[id.0].cases.iter().any(|c| c.payload == Some(meta.ty))))
}
pub(super) fn verify(
    program: &VerifiedProgram,
    input: ConceptInput,
) -> Result<VerifiedConcepts, VerificationError> {
    preflight(program, &input)?;
    let sources: BTreeSet<_> = program
        .sources()
        .iter()
        .map(|s| (s.file(), s.revision()))
        .collect();
    if sources.len() != program.sources().len()
        || sources.len() != input.ownership.source_count()
        || program.sources().iter().any(|source| {
            input
                .ownership
                .snapshot(source.file(), source.revision())
                .is_none_or(|owned| owned.text() != source.text())
        })
    {
        return Err(err(V::ConceptSourceMapMismatch));
    }
    let all = safety::types(program);
    if program.metadata().len() != all.len() - 5
        || all
            .iter()
            .skip(5)
            .any(|ty| safety::meta(program, *ty).is_none())
    {
        return Err(err(V::ConceptSemanticRowsIncomplete));
    }
    let mut facts = BTreeMap::new();
    for fact in &input.source_concepts {
        let declaration = input
            .ownership
            .declaration(&fact.declaration)
            .ok_or_else(|| err(V::ConceptSourceTypeMissing))?;
        let at = declaration.declaration_span();
        if !matches!(declaration.kind(), SymbolKind::Record | SymbolKind::Variant)
            || fact.type_parameters > crate::MAX_PARAMETERS
            || fact.representation == SourceRepresentation::Ordinary
                && (fact.comparison != SourceComparison::Structural
                    || declaration.kind() == SymbolKind::Variant
                        && fact
                            .members
                            .iter()
                            .any(|m| m.access != MemberAccess::Public))
            || fact.representation == SourceRepresentation::Closed
                && fact.comparison == SourceComparison::Structural
            || facts
                .insert(fact.declaration.clone(), fact.clone())
                .is_some()
        {
            return Err(err(V::ConceptSourceTypeMismatch).at(at));
        }
        if let SourceComparison::EqualityKey {
            function,
            substitution,
            requirements,
            result,
        }
        | SourceComparison::OrderedKey {
            function,
            substitution,
            requirements,
            result,
        } = &fact.comparison
            && (function.module != fact.declaration.module
                || !plans::valid_source_result(result, &fact.declaration, fact.type_parameters)
                || function.kind != SymbolKind::Function
                || input.ownership.declaration(function).is_none()
                || substitution.len() != fact.type_parameters
                || substitution.iter().copied().collect::<BTreeSet<_>>()
                    != (0..fact.type_parameters).collect()
                || requirements
                    .iter()
                    .any(|r| r.argument >= fact.type_parameters)
                || requirements
                    .iter()
                    .map(|r| r.argument)
                    .collect::<BTreeSet<_>>()
                    .len()
                    != requirements.len())
        {
            return Err(err(V::ConceptSelectedKeyMismatch).at(at));
        }
        let mut names = BTreeSet::new();
        for member in &fact.members {
            let key = SymbolKey {
                module: fact.declaration.module.clone(),
                kind: if declaration.kind() == SymbolKind::Record {
                    SymbolKind::Field
                } else {
                    SymbolKind::Case
                },
                name: vec![fact.declaration.name[0].clone(), member.name.clone()],
            };
            if !names.insert(&member.name) || input.ownership.declaration(&key).is_none() {
                return Err(err(V::ConceptSourceTypeMismatch).at(at));
            }
        }
    }
    let mut origins = BTreeSet::new();
    for (function, origin) in program.functions().iter().zip(&input.function_origins) {
        let FunctionOrigin::Source(source) = origin else {
            continue;
        };
        input.ownership.verify_function_origin(
            source,
            function.span,
            program.records(),
            program.variants(),
        )?;
        if source.declaration.kind != SymbolKind::Function && !source.type_arguments.is_empty() {
            return Err(err(V::SourceFunctionTypeArgumentInvalid).at(function.span));
        }
        if !origins.insert((
            source.declaration.clone(),
            source.type_arguments.clone(),
            source.derivation,
        )) {
            return Err(err(V::ConceptDuplicateFunctionOrigin).at(function.span));
        }
    }
    for meta in program.metadata() {
        semantics(program, &input, &facts, meta)?;
    }
    let safety = safety::derive(program)?;
    for meta in program.metadata() {
        if meta.semantics.as_ref().expect("preflight").safety != safety[&meta.ty] {
            return Err(err(V::ConceptSafetyMismatch).at(span(program, meta.ty)));
        }
    }
    let (index, needs_source) = plans::verify(program, &input, &safety)?;
    let context = templates::Context {
        records: program.records(),
        variants: program.variants(),
        metadata: program.metadata(),
        plans: &input.comparison_plans,
    };
    let mut admitted = templates::verify(&context, program.functions(), &input.function_origins)
        .map_err(|e| err(V::ConceptTemplateMismatch).detail(e.to_string()))?;
    for (id, origin) in input.function_origins.iter().enumerate() {
        if let FunctionOrigin::Generated {
            recipe: GeneratedRecipe::ExistingLowering(recipe),
        } = origin
            && lowering::verify(program, &input, FunctionId(id), recipe)?
        {
            admitted.push(FunctionId(id));
        }
    }
    access::verify(program, &input, &index, &needs_source, &admitted)?;
    Ok(VerifiedConcepts {
        ownership: input.ownership,
        source_concepts: facts,
        origins: input.function_origins,
        plans: input.comparison_plans,
        index,
        needs_source,
        safety,
    })
}
