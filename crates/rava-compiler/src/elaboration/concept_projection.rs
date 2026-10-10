//! Concrete compiler-side projection of the checked concept and callable contracts.
use super::{Prepared, normalize::concepts::NormalizedComparison, source_origins};
use crate::records::Types;
use rava_core::{self as core, FunctionId, Type, TypeMetadata, TypeRole, concepts::*};
use rava_source::{Diagnostic, Span};
use std::collections::BTreeMap;

mod carriers;
mod plans;
pub(crate) use carriers::extend as extend_carriers;

fn failure(check: core::verification::Check, span: Span) -> Diagnostic {
    core::VerificationError::new(check).at(span).diagnostic()
}
fn unresolved(span: Span) -> Diagnostic {
    failure(core::verification::Check::ConceptSelectedKeyMismatch, span)
}

/// Complete aggregate rows, including the closed storage layout and neutral
/// closure environments. The core verifier independently checks these facts.
pub(crate) fn metadata(
    prepared: &Prepared,
    types: &Types,
    names: &BTreeMap<String, FunctionId>,
    span: Span,
) -> Result<Vec<TypeMetadata>, Diagnostic> {
    let mut rows = Vec::with_capacity(prepared.roles.len());
    for (name, role, display_name) in &prepared.roles {
        let ty = *types.names.get(name).ok_or_else(|| unresolved(span))?;
        let nominal = prepared
            .nominals
            .get(name)
            .map(|nominal| {
                Ok(core::NominalIdentity {
                    declaration: nominal.origin.key.clone(),
                    arguments: nominal
                        .arguments
                        .iter()
                        .map(|a| types.resolve(a).map(Type::native_kind))
                        .collect::<Result<_, Diagnostic>>()?,
                    public: nominal.origin.public,
                })
            })
            .transpose()?;
        rows.push(TypeMetadata {
            semantics: None,
            ty,
            role: TypeRole::from_code(*role).map_err(|e| e.diagnostic())?,
            display_name: display_name.clone(),
            nominal,
            form: prepared.forms.get(name).cloned(),
            rule_public: prepared.rule_public.get(name).copied(),
        });
    }
    let safety =
        derive_layout_safety(&types.records, &types.variants, &rows).map_err(|e| e.diagnostic())?;
    for ((name, _, _), row) in prepared.roles.iter().zip(&mut rows) {
        let (access, construction, comparison) = if let Some(concept) = prepared.concepts.get(name)
        {
            let comparison = match &concept.comparison {
                NormalizedComparison::None => ComparisonSemantics::None,
                NormalizedComparison::Structural => ComparisonSemantics::Structural,
                NormalizedComparison::Selected {
                    capability,
                    function,
                    result,
                } => {
                    let function = function
                        .as_ref()
                        .map(|name| names.get(name).copied().ok_or_else(|| unresolved(span)))
                        .transpose()?;
                    let result = types.resolve(result)?;
                    match capability {
                        rava_syntax::ComparisonCapability::Equality => {
                            ComparisonSemantics::EqualityKey { function, result }
                        }
                        rava_syntax::ComparisonCapability::Order => {
                            ComparisonSemantics::OrderedKey { function, result }
                        }
                    }
                }
            };
            (concept.access.clone(), concept.construction, comparison)
        } else if row.role == TypeRole::Nominal && row.nominal.is_none() && row.form.is_none() {
            // derive_layout_safety has validated the captured-field layout and
            // its use as a payload of a concrete Function alternative.
            (
                RepresentationAccess::RuntimeOnly,
                Construction::RuntimeOnly,
                ComparisonSemantics::None,
            )
        } else {
            let fields = match row.ty {
                Type::Record(id) => types.records[id.0].fields.len(),
                _ => 0,
            };
            let (access, construction) =
                existing_type_permissions(row, fields).ok_or_else(|| {
                    failure(
                        core::verification::Check::ConceptCatalogIdentityInvalid,
                        span,
                    )
                })?;
            let comparison = match row.role {
                TypeRole::Function => ComparisonSemantics::None,
                TypeRole::Validated => ComparisonSemantics::Structural,
                _ => ComparisonSemantics::ExistingBuiltin {
                    contract: row
                        .nominal
                        .as_ref()
                        .ok_or_else(|| unresolved(span))?
                        .declaration
                        .clone(),
                },
            };
            (access, construction, comparison)
        };
        row.semantics = Some(TypeSemantics {
            access,
            construction,
            comparison,
            safety: safety[&row.ty],
        });
    }
    Ok(rows)
}

pub(crate) fn input(
    prepared: &Prepared,
    types: &Types,
    names: &BTreeMap<String, FunctionId>,
    metadata: &[TypeMetadata],
    calls: &crate::standard_intrinsics::Calls,
    span: Span,
) -> Result<ConceptInput, Diagnostic> {
    let ownership = calls
        .source_ownership
        .as_ref()
        .ok_or_else(|| failure(core::verification::Check::ConceptSourceMapMismatch, span))?
        .clone()?;
    let function_origins = prepared
        .module
        .functions
        .iter()
        .map(|f| {
            let origin = prepared.function_origins.get(&f.name).ok_or_else(|| {
                failure(
                    core::verification::Check::ConceptFunctionOriginsIncomplete,
                    f.span,
                )
            })?;
            Ok(match origin {
                source_origins::NormalizedOrigin::Source { origin, arguments } => {
                    FunctionOrigin::Source(core::source_ownership::SourceFunctionOrigin {
                        declaration: origin.declaration.clone(),
                        type_arguments: arguments
                            .iter()
                            .map(|ty| types.resolve(ty))
                            .collect::<Result<_, _>>()?,
                        derivation: origin.derivation,
                        source: origin.source.clone(),
                        declaration_span: origin.declaration_span,
                    })
                }
                source_origins::NormalizedOrigin::Generated(recipe) => {
                    use source_origins::LoweringKind as Source;
                    let kind = match &recipe.kind {
                        Source::Prelude { operation } => LoweringKind::Prelude {
                            operation: operation.clone(),
                        },
                        Source::ClosureDispatch => LoweringKind::ClosureDispatch,
                        Source::ClosureConstruct { case } => {
                            LoweringKind::ClosureConstruct { case: *case }
                        }
                        Source::RuleCheck {
                            rule,
                            fingerprint,
                            label,
                            case,
                            must,
                        } => LoweringKind::RuleCheck {
                            rule: rule.clone(),
                            fingerprint: fingerprint.clone(),
                            label: label.clone(),
                            case: *case,
                            must: *must,
                        },
                    };
                    let types = recipe
                        .types
                        .iter()
                        .map(|ty| types.resolve(ty))
                        .collect::<Result<_, _>>()?;
                    let targets = recipe
                        .targets
                        .iter()
                        .map(|name| names.get(name).copied().ok_or_else(|| unresolved(f.span)))
                        .collect::<Result<_, _>>()?;
                    FunctionOrigin::Generated {
                        recipe: GeneratedRecipe::ExistingLowering(LoweringRecipe {
                            version: 1,
                            kind,
                            types,
                            targets,
                        }),
                    }
                }
            })
        })
        .collect::<Result<_, Diagnostic>>()?;
    let mut comparison_plans = Vec::new();
    plans::extend(
        types,
        metadata,
        &prepared.source_concepts,
        &mut comparison_plans,
        span,
    )?;
    Ok(ConceptInput {
        ownership,
        source_concepts: prepared.source_concepts.clone(),
        function_origins,
        comparison_plans,
    })
}
