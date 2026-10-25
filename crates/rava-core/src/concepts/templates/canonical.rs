use super::*;
use crate::{BlockId, Operation, Register, Terminator};
use std::collections::VecDeque;

/// Compare exact bodies after numbering blocks by edge order and registers by
/// definition order. Source validity is checked against the retained snapshots.
pub(crate) fn equivalent(actual: &Function, expected: &Function) -> Result<()> {
    balanced_work(actual)?;
    if normalize(actual)? == normalize(expected)? {
        Ok(())
    } else {
        Err(TemplateError::Body)
    }
}
fn normalize(function: &Function) -> Result<Function> {
    if function.blocks.is_empty() {
        return Err(TemplateError::Body);
    }
    for (resource, maximum, observed) in [
        (
            "comparison helper blocks",
            crate::MAX_BLOCKS,
            function.blocks.len(),
        ),
        (
            "comparison helper registers",
            crate::MAX_REGISTERS,
            function.registers.len(),
        ),
    ] {
        if observed > maximum {
            return Err(TemplateError::Budget {
                resource,
                maximum,
                observed,
            });
        }
    }
    let mut block_map = vec![None; function.blocks.len()];
    let mut order = vec![];
    let mut pending = VecDeque::from([BlockId(0)]);
    block_map[0] = Some(BlockId(0));
    let mut next = 1;
    while let Some(id) = pending.pop_front() {
        order.push(id);
        let successors = match &function.blocks[id.0].terminator {
            Terminator::Jump { target, .. } => vec![*target],
            Terminator::Branch { yes, no, .. } => vec![*yes, *no],
            _ => vec![],
        };
        for successor in successors {
            let mapped = block_map.get_mut(successor.0).ok_or(TemplateError::Body)?;
            if mapped.is_none() {
                *mapped = Some(BlockId(next));
                next += 1;
                pending.push_back(successor);
            }
        }
    }
    if order.len() != function.blocks.len() {
        return Err(TemplateError::Body);
    }
    let mut register_map = vec![None; function.registers.len()];
    let mut definition_order = vec![];
    let mut define = |register: Register| -> Result<()> {
        let mapped = register_map
            .get_mut(register.0)
            .ok_or(TemplateError::Body)?;
        if mapped.is_some() {
            return Err(TemplateError::Body);
        }
        *mapped = Some(Register(definition_order.len()));
        definition_order.push(register);
        Ok(())
    };
    for parameter in &function.parameters {
        define(parameter.register)?;
    }
    for id in &order {
        let block = &function.blocks[id.0];
        for parameter in &block.parameters {
            define(*parameter)?;
        }
        for instruction in &block.instructions {
            define(instruction.destination)?;
        }
    }
    if definition_order.len() != function.registers.len() {
        return Err(TemplateError::Body);
    }
    let reg = |r: Register| {
        register_map
            .get(r.0)
            .copied()
            .flatten()
            .ok_or(TemplateError::Body)
    };
    let block = |b: BlockId| {
        block_map
            .get(b.0)
            .copied()
            .flatten()
            .ok_or(TemplateError::Body)
    };
    let regs = |values: &[Register]| values.iter().map(|r| reg(*r)).collect::<Result<Vec<_>>>();
    let mut result = function.clone();
    result.name.clear();
    result.registers = definition_order
        .iter()
        .map(|r| {
            let mut v = function.registers[r.0].clone();
            v.name = None;
            v.span = function.span;
            v
        })
        .collect();
    for parameter in &mut result.parameters {
        parameter.register = reg(parameter.register)?;
        parameter.label.clear();
        parameter.span = function.span;
    }
    result.blocks = order
        .iter()
        .map(|id| function.blocks[id.0].clone())
        .collect();
    for b in &mut result.blocks {
        b.parameters = regs(&b.parameters)?;
        for instruction in &mut b.instructions {
            instruction.destination = reg(instruction.destination)?;
            instruction.span = function.span;
            use Operation::*;
            instruction.operation = match &instruction.operation {
                Adapter {
                    adapter,
                    operation,
                    arguments,
                    callbacks,
                } => Adapter {
                    adapter: *adapter,
                    operation: *operation,
                    arguments: regs(arguments)?,
                    callbacks: callbacks.clone(),
                },
                Tasks {
                    function,
                    arguments,
                    until_imperfect,
                } => Tasks {
                    function: *function,
                    arguments: regs(arguments)?,
                    until_imperfect: *until_imperfect,
                },
                HttpServe {
                    function,
                    arguments,
                } => HttpServe {
                    function: *function,
                    arguments: regs(arguments)?,
                },
                Workers {
                    function,
                    arguments,
                } => Workers {
                    function: *function,
                    arguments: regs(arguments)?,
                },
                Collection {
                    operation,
                    arguments,
                } => Collection {
                    operation: *operation,
                    arguments: regs(arguments)?,
                },
                ConstructVariant {
                    variant,
                    case,
                    payload,
                } => ConstructVariant {
                    variant: *variant,
                    case: *case,
                    payload: payload.map(reg).transpose()?,
                },
                IsCase {
                    value,
                    variant,
                    case,
                } => IsCase {
                    value: reg(*value)?,
                    variant: *variant,
                    case: *case,
                },
                VariantPayload {
                    value,
                    variant,
                    case,
                } => VariantPayload {
                    value: reg(*value)?,
                    variant: *variant,
                    case: *case,
                },
                ConstructRecord { record, fields } => ConstructRecord {
                    record: *record,
                    fields: regs(fields)?,
                },
                ProjectField {
                    value,
                    record,
                    field,
                } => ProjectField {
                    value: reg(*value)?,
                    record: *record,
                    field: *field,
                },
                RenewScope(r) => RenewScope(reg(*r)?),
                EndScope(r) => EndScope(reg(*r)?),
                Concatenate(a, b) => Concatenate(reg(*a)?, reg(*b)?),
                AsNumber(r) => AsNumber(reg(*r)?),
                Negate(r) => Negate(reg(*r)?),
                Not(r) => Not(reg(*r)?),
                Add(a, b) => Add(reg(*a)?, reg(*b)?),
                Subtract(a, b) => Subtract(reg(*a)?, reg(*b)?),
                Multiply(a, b) => Multiply(reg(*a)?, reg(*b)?),
                Divide(a, b) => Divide(reg(*a)?, reg(*b)?),
                Compare(op, a, b) => Compare(*op, reg(*a)?, reg(*b)?),
                Call {
                    function,
                    arguments,
                } => Call {
                    function: *function,
                    arguments: regs(arguments)?,
                },
                BeginScope
                | BeginSemanticWork
                | SemanticWorkTick
                | EndSemanticWork
                | String(_)
                | Integer { .. }
                | Number { .. }
                | Bool(_)
                | Unit => instruction.operation.clone(),
            };
        }
        b.terminator = match &b.terminator {
            Terminator::Trap => Terminator::Trap,
            Terminator::Return(r) => Terminator::Return(reg(*r)?),
            Terminator::Jump { target, arguments } => Terminator::Jump {
                target: block(*target)?,
                arguments: regs(arguments)?,
            },
            Terminator::Branch { condition, yes, no } => Terminator::Branch {
                condition: reg(*condition)?,
                yes: block(*yes)?,
                no: block(*no)?,
            },
            Terminator::TailCall {
                function,
                arguments,
            } => Terminator::TailCall {
                function: *function,
                arguments: regs(arguments)?,
            },
        };
    }
    Ok(result)
}

/// Count region membership, including each branch and loop edge. A normal
/// function exit always settles its own nesting level before returning.
pub(super) fn balanced_work(function: &Function) -> Result<()> {
    if function.blocks.is_empty() || function.blocks.len() > crate::MAX_BLOCKS {
        return Err(TemplateError::WorkBalance);
    }
    let mut incoming = vec![None; function.blocks.len()];
    incoming[0] = Some(0usize);
    let mut pending = vec![0];
    while let Some(index) = pending.pop() {
        let mut depth = incoming[index].ok_or(TemplateError::WorkBalance)?;
        for instruction in &function.blocks[index].instructions {
            match instruction.operation {
                Operation::BeginSemanticWork => {
                    depth = depth
                        .checked_add(1)
                        .filter(|n| *n <= crate::MAX_BLOCKS)
                        .ok_or(TemplateError::WorkBalance)?;
                }
                Operation::SemanticWorkTick if depth == 0 => {
                    return Err(TemplateError::WorkBalance);
                }
                Operation::EndSemanticWork => {
                    depth = depth.checked_sub(1).ok_or(TemplateError::WorkBalance)?;
                }
                _ => {}
            }
        }
        let successors = match &function.blocks[index].terminator {
            Terminator::Jump { target, .. } => vec![target.0],
            Terminator::Branch { yes, no, .. } => vec![yes.0, no.0],
            _ if depth != 0 => return Err(TemplateError::WorkBalance),
            _ => vec![],
        };
        for successor in successors {
            let entry = incoming
                .get_mut(successor)
                .ok_or(TemplateError::WorkBalance)?;
            if let Some(prior) = *entry {
                if prior != depth {
                    return Err(TemplateError::WorkBalance);
                }
            } else {
                *entry = Some(depth);
                pending.push(successor);
            }
        }
    }
    if incoming.iter().any(Option::is_none) {
        return Err(TemplateError::WorkBalance);
    }
    Ok(())
}
