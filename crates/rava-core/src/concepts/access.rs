use super::*;
use crate::{Comparison, Operation};
use rava_source::identity::ModuleIdentity;

fn allowed(
    program: &VerifiedProgram,
    ty: Type,
    owner: Option<&ModuleIdentity>,
    construction: bool,
    field: Option<usize>,
) -> bool {
    let meta = safety::meta(program, ty).expect("complete metadata");
    let semantics = meta.semantics.as_ref().expect("complete semantics");
    let owns = meta
        .nominal
        .as_ref()
        .is_some_and(|n| Some(&n.declaration.module) == owner);
    if meta.nominal.as_ref().is_some_and(|n| !n.public) && !owns {
        return false;
    }
    if construction {
        return match semantics.construction {
            Construction::Public => true,
            Construction::Owner => owns,
            Construction::RuntimeOnly => false,
        };
    }
    match &semantics.access {
        RepresentationAccess::Closed => owns,
        RepresentationAccess::RuntimeOnly => false,
        RepresentationAccess::Ordinary { fields } => {
            field.is_none_or(|f| fields.get(f) == Some(&MemberAccess::Public) || owns)
        }
    }
}
fn compared(
    program: &VerifiedProgram,
    op: CollectionOp,
    args: &[Type],
) -> Result<Option<(Type, ComparisonCapability)>, VerificationError> {
    use CollectionOp::*;
    use ComparisonCapability::{Equality, Order};
    let first = || {
        args.first()
            .copied()
            .ok_or_else(|| err(V::CollectionArgumentCountMismatch))
    };
    Ok(match op {
        SetFromList => Some((plans::list_element(program, first()?)?, Equality)),
        DictionaryFromPairs | CheckedDictionary | Unique | Group | SortAscending
        | SortDescending => {
            let pair = plans::list_element(program, first()?)?;
            Some((
                plans::field(program, pair, 0)?,
                if matches!(op, SortAscending | SortDescending) {
                    Order
                } else {
                    Equality
                },
            ))
        }
        SetUnion | SetIntersection | SetDifference => {
            Some((plans::set_element(program, first()?)?, Equality))
        }
        Contains | DictionaryLookup => Some((first()?, Equality)),
        OrderedValues => Some((plans::set_element(program, first()?)?, Order)),
        OrderedEntries => Some((plans::dictionary_elements(program, first()?)?.0, Order)),
        // Remaining kernels operate on primitives/catalog kinds or do not compare values.
        _ => None,
    })
}
fn raw(
    input: &ConceptInput,
    index: &plans::Index,
    needs_source: &[bool],
    ty: Type,
    capability: ComparisonCapability,
) -> Result<(), VerificationError> {
    let id = index[&(ty, capability)];
    if matches!(input.comparison_plans[id.0].kind, PlanKind::None) {
        return Err(err(V::ConceptComparisonUnsupported));
    }
    if needs_source[id.0] {
        return Err(err(V::ConceptRawComparisonBypass));
    }
    Ok(())
}
pub(super) fn verify(
    program: &VerifiedProgram,
    input: &ConceptInput,
    index: &plans::Index,
    needs_source: &[bool],
    admitted: &[FunctionId],
) -> Result<(), VerificationError> {
    for (function_index, (function, origin)) in program
        .functions()
        .iter()
        .zip(&input.function_origins)
        .enumerate()
    {
        let canonical = admitted.contains(&FunctionId(function_index));
        let owner = match origin {
            FunctionOrigin::Source(source) => Some(&source.declaration.module),
            FunctionOrigin::Generated { .. } => None,
        };
        for block in &function.blocks {
            for instruction in &block.instructions {
                if !canonical
                    && matches!(
                        instruction.operation,
                        Operation::BeginSemanticWork
                            | Operation::SemanticWorkTick
                            | Operation::EndSemanticWork
                    )
                {
                    return Err(err(V::ConceptGeneratedRecipeUnavailable)
                        .at(instruction.span)
                        .in_function(&function.name));
                }
                let access = match &instruction.operation {
                    Operation::ConstructRecord { record, .. } => {
                        Some((Type::Record(*record), true, None))
                    }
                    Operation::ConstructVariant { variant, .. } => {
                        Some((Type::Variant(*variant), true, None))
                    }
                    Operation::ProjectField { record, field, .. } => {
                        Some((Type::Record(*record), false, Some(*field)))
                    }
                    Operation::IsCase { variant, .. }
                    | Operation::VariantPayload { variant, .. } => {
                        Some((Type::Variant(*variant), false, None))
                    }
                    _ => None,
                };
                if let Some((ty, construction, field)) = access
                    && !canonical
                    && !allowed(program, ty, owner, construction, field)
                {
                    return Err(err(V::ConceptRepresentationAccessDenied)
                        .at(instruction.span)
                        .in_function(&function.name));
                }
                let comparison = match &instruction.operation {
                    Operation::Compare(relation, left, _) => Some((
                        function.registers[left.0].ty,
                        if matches!(relation, Comparison::Equal | Comparison::Unequal) {
                            ComparisonCapability::Equality
                        } else {
                            ComparisonCapability::Order
                        },
                    )),
                    Operation::Collection {
                        operation,
                        arguments,
                    } => {
                        let args: Vec<_> = arguments
                            .iter()
                            .map(|r| function.registers[r.0].ty)
                            .collect();
                        compared(program, *operation, &args).map_err(|e| e.at(instruction.span))?
                    }
                    _ => None,
                };
                if let Some((ty, capability)) = comparison {
                    raw(input, index, needs_source, ty, capability)
                        .map_err(|e| e.at(instruction.span).in_function(&function.name))?;
                }
            }
        }
    }
    Ok(())
}
