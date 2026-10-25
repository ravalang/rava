//! Allocation-scope structure across branches and loop backedges.
use super::*;
use crate::verification::Check as V;

pub const MAX_ALLOCATION_SCOPES: usize = 128;

/// Validate scope identities on every edge and return each block's entry depth.
/// Function exits unwind their entire stack in the native backend.
fn allocation_stacks(function: &Function) -> Result<Vec<Vec<Register>>, VerificationError> {
    if function.blocks.is_empty() || function.blocks.len() > MAX_BLOCKS {
        return Err(err(V::InvalidAllocationScopeGraphDimensions));
    }
    let mut incoming: Vec<Option<Vec<Register>>> = vec![None; function.blocks.len()];
    incoming[0] = Some(Vec::new());
    let mut pending = vec![0];
    while let Some(index) = pending.pop() {
        let mut stack = incoming[index].clone().expect("queued scope stack");
        let block = &function.blocks[index];
        for instruction in &block.instructions {
            match instruction.operation {
                Operation::BeginScope => {
                    if stack.len() >= MAX_ALLOCATION_SCOPES {
                        return Err(err(V::AllocationScopeDepthExceeded));
                    }
                    stack.push(instruction.destination);
                }
                Operation::RenewScope(_) if stack.is_empty() => {
                    return Err(err(V::AllocationRenewalRequiresAScope));
                }
                Operation::EndScope(_) => {
                    stack
                        .pop()
                        .ok_or_else(|| err(V::AllocationEndRequiresAScope))?;
                }
                _ => {}
            }
        }
        let successors = match &block.terminator {
            Terminator::Jump { target, .. } => vec![target.0],
            Terminator::Branch { yes, no, .. } => vec![yes.0, no.0],
            _ => vec![],
        };
        for successor in successors {
            let entry = incoming
                .get_mut(successor)
                .ok_or_else(|| err(V::InvalidAllocationScopeEdge))?;
            match entry {
                Some(previous) if *previous != stack => {
                    return Err(err(V::AllocationScopeStacksDifferAcrossControlFlowEdges));
                }
                Some(_) => {}
                None => {
                    *entry = Some(stack.clone());
                    pending.push(successor);
                }
            }
        }
    }
    incoming
        .into_iter()
        .map(|stack| stack.ok_or_else(|| err(V::UnreachableAllocationScopeBlock)))
        .collect()
}

pub fn allocation_depths(function: &Function) -> Result<Vec<usize>, VerificationError> {
    allocation_stacks(function).map(|stacks| stacks.iter().map(Vec::len).collect())
}

fn operands(operation: &Operation) -> Vec<Register> {
    match operation {
        Operation::ConstructVariant { payload, .. } => payload.iter().copied().collect(),
        Operation::IsCase { value, .. } | Operation::VariantPayload { value, .. } => vec![*value],
        Operation::ConstructRecord { fields, .. } => fields.clone(),
        Operation::ProjectField { value, .. } => vec![*value],
        Operation::RenewScope(r)
        | Operation::EndScope(r)
        | Operation::AsNumber(r)
        | Operation::Negate(r)
        | Operation::Not(r) => vec![*r],
        Operation::Add(a, b)
        | Operation::Subtract(a, b)
        | Operation::Multiply(a, b)
        | Operation::Divide(a, b)
        | Operation::Concatenate(a, b)
        | Operation::Compare(_, a, b) => vec![*a, *b],
        Operation::Call { arguments, .. }
        | Operation::Tasks { arguments, .. }
        | Operation::Workers { arguments, .. }
        | Operation::HttpServe { arguments, .. }
        | Operation::Collection { arguments, .. }
        | Operation::Adapter { arguments, .. } => arguments.clone(),
        _ => vec![],
    }
}
fn exit_operands(terminator: &Terminator) -> Vec<Register> {
    match terminator {
        Terminator::Trap => vec![],
        Terminator::Return(r) => vec![*r],
        Terminator::Jump { arguments, .. } | Terminator::TailCall { arguments, .. } => {
            arguments.clone()
        }
        Terminator::Branch { condition, .. } => vec![*condition],
    }
}
fn bit(mask: &[u64], register: Register) -> bool {
    mask[register.0 / 64] & (1 << (register.0 % 64)) != 0
}
fn set(mask: &mut [u64], register: Register, value: bool) {
    let cell = &mut mask[register.0 / 64];
    let flag = 1 << (register.0 % 64);
    if value {
        *cell |= flag;
    } else {
        *cell &= !flag;
    }
}

/// Reject uses of handles reclaimed by scope renewal or completion.
/// Structural/type verification runs first, establishing all register indices.
pub(super) fn verify_lifetimes(function: &Function) -> Result<(), VerificationError> {
    let stacks = allocation_stacks(function)?;
    let mut owned = std::collections::BTreeMap::<Register, Vec<Register>>::new();
    for (index, block) in function.blocks.iter().enumerate() {
        let mut stack = stacks[index].clone();
        for register in &block.parameters {
            if function.registers[register.0].ty.is_managed()
                && let Some(scope) = stack.last()
            {
                owned.entry(*scope).or_default().push(*register);
            }
        }
        for instruction in &block.instructions {
            match instruction.operation {
                Operation::BeginScope => stack.push(instruction.destination),
                Operation::EndScope(_) => {
                    stack.pop();
                }
                _ => {}
            }
            if function.registers[instruction.destination.0]
                .ty
                .is_managed()
                && let Some(scope) = stack.last()
            {
                owned
                    .entry(*scope)
                    .or_default()
                    .push(instruction.destination);
            }
        }
    }
    let words = function.registers.len().div_ceil(64);
    let mut incoming = vec![vec![0_u64; words]; function.blocks.len()];
    let mut visited = vec![false; function.blocks.len()];
    let mut queued = vec![false; function.blocks.len()];
    let mut pending = std::collections::VecDeque::from([0]);
    queued[0] = true;
    while let Some(index) = pending.pop_front() {
        queued[index] = false;
        visited[index] = true;
        let block = &function.blocks[index];
        let mut invalid = incoming[index].clone();
        let mut stack = stacks[index].clone();
        for register in &block.parameters {
            set(&mut invalid, *register, false);
        }
        for instruction in &block.instructions {
            for register in operands(&instruction.operation) {
                if bit(&invalid, register) {
                    return Err(err(V::ManagedOperandWasReclaimedByItsAllocationScope));
                }
            }
            match instruction.operation {
                Operation::BeginScope => stack.push(instruction.destination),
                Operation::EndScope(_) | Operation::RenewScope(_) => {
                    let scope = *stack.last().expect("verified live scope");
                    for register in owned.get(&scope).into_iter().flatten() {
                        set(&mut invalid, *register, true);
                    }
                    if matches!(instruction.operation, Operation::EndScope(_)) {
                        stack.pop();
                    }
                }
                _ => {}
            }
            set(&mut invalid, instruction.destination, false);
        }
        for register in exit_operands(&block.terminator) {
            if bit(&invalid, register) {
                return Err(err(V::ManagedExitValueWasReclaimedByItsAllocationScope));
            }
        }
        let successors = match &block.terminator {
            Terminator::Jump { target, .. } => vec![target.0],
            Terminator::Branch { yes, no, .. } => vec![yes.0, no.0],
            _ => vec![],
        };
        for successor in successors {
            let mut changed = !visited[successor];
            for (input, output) in incoming[successor].iter_mut().zip(&invalid) {
                let merged = *input | *output;
                changed |= merged != *input;
                *input = merged;
            }
            if changed && !queued[successor] {
                pending.push_back(successor);
                queued[successor] = true;
            }
        }
    }
    Ok(())
}
