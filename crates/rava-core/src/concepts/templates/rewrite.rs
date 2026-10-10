//! Deterministic dispatch shared by compiler publication and canonical lowering
//! admission. Operands are already registers and keep their original evaluation.
use super::*;
use crate::{Comparison, Instruction, Operation, Register, RegisterInfo};

fn source_plan(context: &Context<'_>, id: PlanId) -> Result<bool> {
    let mut visited = std::collections::BTreeSet::new();
    let mut queue = vec![id];
    while let Some(id) = queue.pop() {
        if !visited.insert(id) {
            continue;
        }
        if visited.len() > crate::MAX_SEMANTIC_FACTS {
            return Err(TemplateError::Budget {
                resource: "comparison plan visits",
                maximum: crate::MAX_SEMANTIC_FACTS,
                observed: visited.len(),
            });
        }
        match &context.plan(id)?.kind {
            PlanKind::SelectedKey { .. } => return Ok(true),
            PlanKind::Structural { children, .. } => queue.extend(children.iter().copied()),
            PlanKind::None | PlanKind::Legacy => {}
        }
    }
    Ok(false)
}
pub fn requested_recipe(
    context: &Context<'_>,
    function: &Function,
    instruction: &Instruction,
) -> Result<Option<HelperRecipe>> {
    match &instruction.operation {
        Operation::Compare(relation, left, _) => {
            let ty = function
                .registers
                .get(left.0)
                .ok_or(TemplateError::Recipe)?
                .ty;
            let capability = if matches!(relation, Comparison::Equal | Comparison::Unequal) {
                ComparisonCapability::Equality
            } else {
                ComparisonCapability::Order
            };
            let plan = context.plan_for(ty, capability)?;
            if source_plan(context, plan)? {
                Ok(Some(comparison_recipe(context, plan)?))
            } else {
                Ok(None)
            }
        }
        Operation::Collection {
            operation,
            arguments,
        } => {
            let mut types = arguments
                .iter()
                .map(|r| {
                    function
                        .registers
                        .get(r.0)
                        .map(|i| i.ty)
                        .ok_or(TemplateError::Recipe)
                })
                .collect::<Result<Vec<_>>>()?;
            let Some((ty, capability)) = compared_collection(context, *operation, &types)? else {
                return Ok(None);
            };
            let plan = context.plan_for(ty, capability)?;
            if !source_plan(context, plan)? {
                return Ok(None);
            }
            types.push(
                function
                    .registers
                    .get(instruction.destination.0)
                    .ok_or(TemplateError::Recipe)?
                    .ty,
            );
            Ok(Some(HelperRecipe {
                version: RECIPE_VERSION,
                operation: HelperOperation::Collection(*operation),
                types,
                plans: vec![plan],
            }))
        }
        _ => Ok(None),
    }
}
fn register(function: &mut Function, ty: Type, span: Span) -> Result<Register> {
    if function.registers.len() >= crate::MAX_REGISTERS {
        return Err(TemplateError::Budget {
            resource: "comparison rewrite registers",
            maximum: crate::MAX_REGISTERS,
            observed: function.registers.len().saturating_add(1),
        });
    }
    let r = Register(function.registers.len());
    function.registers.push(RegisterInfo {
        ty,
        span,
        name: None,
    });
    Ok(r)
}
pub fn rewrite_function(
    context: &Context<'_>,
    bindings: &Bindings,
    original: &Function,
) -> Result<Function> {
    let mut function = original.clone();
    for (block_index, block) in original.blocks.iter().enumerate() {
        let mut rewritten = Vec::with_capacity(block.instructions.len());
        for instruction in &block.instructions {
            let Some(recipe) = requested_recipe(context, original, instruction)? else {
                rewritten.push(instruction.clone());
                continue;
            };
            let target = bindings.helper(&recipe)?;
            let destination = instruction.destination;
            let span = instruction.span;
            match &instruction.operation {
                Operation::Collection { arguments, .. } => rewritten.push(Instruction {
                    destination,
                    operation: Operation::Call {
                        function: target,
                        arguments: arguments.clone(),
                    },
                    span,
                }),
                Operation::Compare(relation, left, right) => {
                    if *relation == Comparison::Equal {
                        rewritten.push(Instruction {
                            destination,
                            operation: Operation::Call {
                                function: target,
                                arguments: vec![*left, *right],
                            },
                            span,
                        });
                    } else {
                        let result_ty = if *relation == Comparison::Unequal {
                            Type::Bool
                        } else {
                            Type::Int
                        };
                        let result = register(&mut function, result_ty, span)?;
                        rewritten.push(Instruction {
                            destination: result,
                            operation: Operation::Call {
                                function: target,
                                arguments: vec![*left, *right],
                            },
                            span,
                        });
                        let operation = if *relation == Comparison::Unequal {
                            Operation::Not(result)
                        } else {
                            let zero = register(&mut function, Type::Int, span)?;
                            rewritten.push(Instruction {
                                destination: zero,
                                operation: Operation::Integer {
                                    radix: 10,
                                    digits: "0".into(),
                                },
                                span,
                            });
                            Operation::Compare(*relation, result, zero)
                        };
                        rewritten.push(Instruction {
                            destination,
                            operation,
                            span,
                        });
                    }
                }
                _ => return Err(TemplateError::Recipe),
            }
        }
        function.blocks[block_index].instructions = rewritten;
    }
    Ok(function)
}
