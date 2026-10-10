//! Inline loop templates. Every renewal retains the complete live loop state.
use super::builder::Builder;
use super::*;
use crate::{Operation, Register};

pub(super) fn state(needs: &mut Requirements, types: &[Type]) -> Result<()> {
    let shape = CarrierShape::state(types)?;
    if !needs.carriers.contains(&shape) {
        needs.carriers.push(shape);
    }
    Ok(())
}

/// Fold in encounter order. Accumulators are rooted in one nested Pair together
/// with the unvisited input before the loop allocation scope is renewed.
pub(super) fn fold<F>(
    context: &Context<'_>,
    b: &mut Builder,
    input: Register,
    accumulators: &[Register],
    mut step: F,
) -> Result<Vec<Register>>
where
    F: FnMut(&mut Builder, Register, &[Register]) -> Result<Vec<Register>>,
{
    let layout = context.list(b.ty(input))?;
    let mut values = vec![input];
    values.extend_from_slice(accumulators);
    let types: Vec<_> = values.iter().map(|r| b.ty(*r)).collect();
    let state_ty = context.carrier(&CarrierShape::state(&types)?)?;
    b.begin_scope()?;
    let initial = b.state(context, &values)?;
    let (loop_block, params) = b.block(&[state_ty])?;
    let (done, _) = b.block(&[])?;
    let (item, _) = b.block(&[])?;
    b.jump(loop_block, vec![initial]);
    b.enter(loop_block);
    b.tick()?;
    let current = b.unstate(context, params[0], values.len())?;
    let empty = b.is_case(current[0], 0)?;
    b.branch(empty, done, item);
    b.enter(item);
    let (head, tail) = b.uncons(context, current[0])?;
    if b.ty(head) != layout.element {
        return Err(TemplateError::Shape);
    }
    let output = step(b, head, &current[1..])?;
    if output.len() != accumulators.len()
        || output
            .iter()
            .zip(accumulators)
            .any(|(a, e)| b.ty(*a) != b.ty(*e))
    {
        return Err(TemplateError::Shape);
    }
    let mut next = vec![tail];
    next.extend(output);
    let next = b.state(context, &next)?;
    let next = b.renew(next)?;
    b.jump(loop_block, vec![next]);
    b.enter(done);
    let result = b.state(context, &current[1..])?;
    let result = b.end_scope(result)?;
    b.unstate(context, result, accumulators.len())
}

/// Return the suffix beginning at the first matching item, or the empty suffix.
/// No placeholder element or extra Option carrier is necessary.
pub(super) fn find<F>(
    context: &Context<'_>,
    b: &mut Builder,
    input: Register,
    mut predicate: F,
) -> Result<Register>
where
    F: FnMut(&mut Builder, Register) -> Result<Register>,
{
    let ty = b.ty(input);
    context.list(ty)?;
    b.begin_scope()?;
    let (loop_block, params) = b.block(&[ty])?;
    let (done, results) = b.block(&[ty])?;
    let (found, _) = b.block(&[])?;
    let (item, _) = b.block(&[])?;
    let (empty, _) = b.block(&[])?;
    let (next, _) = b.block(&[])?;
    b.jump(loop_block, vec![input]);
    b.enter(loop_block);
    b.tick()?;
    let is_empty = b.is_case(params[0], 0)?;
    b.branch(is_empty, empty, item);
    b.enter(empty);
    b.jump(done, vec![params[0]]);
    b.enter(item);
    let (head, tail) = b.uncons(context, params[0])?;
    b.tick()?;
    let matches = predicate(b, head)?;
    b.branch(matches, found, next);
    b.enter(found);
    b.jump(done, vec![params[0]]);
    b.enter(next);
    let next = b.renew(tail)?;
    b.jump(loop_block, vec![next]);
    b.enter(done);
    b.end_scope(results[0])
}

pub(super) fn reverse_append(
    context: &Context<'_>,
    b: &mut Builder,
    input: Register,
    tail: Register,
) -> Result<Register> {
    if b.ty(input) != b.ty(tail) {
        return Err(TemplateError::Shape);
    }
    let layout = context.list(b.ty(input))?;
    let result = fold(context, b, input, &[tail], |b, head, output| {
        Ok(vec![b.cons(layout, head, output[0])?])
    })?;
    Ok(result[0])
}
pub(super) fn reverse(context: &Context<'_>, b: &mut Builder, input: Register) -> Result<Register> {
    let empty = b.case(b.ty(input), 0, None)?;
    reverse_append(context, b, input, empty)
}
pub(super) fn contains(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    input: Register,
    needle: Register,
    plan: PlanId,
    needle_left: bool,
) -> Result<Register> {
    let function = bindings.helper(&comparison_recipe(context, plan)?)?;
    let found = find(context, b, input, |b, candidate| {
        let args = if needle_left {
            vec![needle, candidate]
        } else {
            vec![candidate, needle]
        };
        b.call(function, args, Type::Bool)
    })?;
    let empty = b.is_case(found, 0)?;
    b.emit(Type::Bool, Operation::Not(empty))
}

/// Branch expression whose arms converge with one rooted, typed result.
pub(super) fn choose<F, G>(
    b: &mut Builder,
    condition: Register,
    result: Type,
    mut yes: F,
    mut no: G,
) -> Result<Register>
where
    F: FnMut(&mut Builder) -> Result<Register>,
    G: FnMut(&mut Builder) -> Result<Register>,
{
    let (yes_block, _) = b.block(&[])?;
    let (no_block, _) = b.block(&[])?;
    let (done, parameters) = b.block(&[result])?;
    b.branch(condition, yes_block, no_block);
    b.enter(yes_block);
    let value = yes(b)?;
    b.jump(done, vec![value]);
    b.enter(no_block);
    let value = no(b)?;
    b.jump(done, vec![value]);
    b.enter(done);
    Ok(parameters[0])
}
