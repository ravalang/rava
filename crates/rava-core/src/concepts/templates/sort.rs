//! Stable bottom-up merging over managed Lists.
use super::*;
use super::{builder::Builder, loops};
use crate::{Comparison, Operation, Register};

#[derive(Clone, Copy)]
struct Strategy {
    plan: PlanId,
    project_key: bool,
    descending: bool,
}

fn input(context: &Context<'_>, recipe: &HelperRecipe) -> Result<(Type, bool, bool)> {
    match recipe.operation {
        HelperOperation::Collection(CollectionOp::OrderedValues) => {
            if context.role(recipe.types[0])? != TypeRole::Set {
                return Err(TemplateError::Shape);
            }
            let list = context.field(recipe.types[0], 0)?;
            if recipe.types[1] != list {
                return Err(TemplateError::Shape);
            }
            Ok((list, false, false))
        }
        HelperOperation::Collection(CollectionOp::OrderedEntries) => {
            if context.role(recipe.types[0])? != TypeRole::Dictionary {
                return Err(TemplateError::Shape);
            }
            let list = context.field(recipe.types[0], 0)?;
            if recipe.types[1] != list {
                return Err(TemplateError::Shape);
            }
            Ok((list, true, false))
        }
        HelperOperation::Collection(
            operation @ (CollectionOp::SortAscending | CollectionOp::SortDescending),
        ) => {
            let (_, row) = context.pair(context.list(recipe.types[0])?.element)?;
            if context.list(recipe.types[1])?.element != row {
                return Err(TemplateError::Shape);
            }
            Ok((
                recipe.types[0],
                true,
                operation == CollectionOp::SortDescending,
            ))
        }
        _ => Err(TemplateError::Recipe),
    }
}
pub(super) fn requirements(
    context: &Context<'_>,
    recipe: &HelperRecipe,
    needs: &mut Requirements,
) -> Result<()> {
    let (list, _, _) = input(context, recipe)?;
    context.list(list)?;
    loops::state(needs, &[list, list])?;
    loops::state(needs, &[list, Type::Int])?;
    loops::state(needs, &[Type::Int, list])?;
    loops::state(needs, &[Type::Int, list, list])?;
    loops::state(needs, &[list, list, list])?;
    if list != needs.result {
        loops::state(needs, &[list, needs.result])?;
        loops::state(needs, &[needs.result, needs.result])?;
    }
    Ok(())
}
pub(super) fn emit(
    context: &Context<'_>,
    bindings: &Bindings,
    recipe: &HelperRecipe,
    b: &mut Builder,
) -> Result<Register> {
    let (list, project_key, descending) = input(context, recipe)?;
    let values = if b.ty(b.arg(0)) == list {
        b.arg(0)
    } else {
        b.field(context, b.arg(0), 0)?
    };
    let zero = b.integer(0)?;
    let one = b.integer(1)?;
    let two = b.integer(2)?;
    let count = loops::fold(context, b, values, &[zero], |b, _, acc| {
        Ok(vec![b.emit(Type::Int, Operation::Add(acc[0], one))?])
    })?[0];
    let state_ty = context.carrier(&CarrierShape::state(&[Type::Int, list])?)?;
    b.begin_scope()?;
    let initial = b.state(context, &[one, values])?;
    let (passes, params) = b.block(&[state_ty])?;
    let (pass_block, _) = b.block(&[])?;
    let (done, _) = b.block(&[])?;
    b.jump(passes, vec![initial]);
    b.enter(passes);
    let state = b.unstate(context, params[0], 2)?;
    let more = b.compare(Comparison::Less, state[0], count)?;
    b.branch(more, pass_block, done);
    b.enter(pass_block);
    let sorted = pass(
        context,
        bindings,
        b,
        state[1],
        state[0],
        Strategy {
            plan: recipe.plans[0],
            project_key,
            descending,
        },
    )?;
    let width = b.emit(Type::Int, Operation::Multiply(state[0], two))?;
    let state = b.state(context, &[width, sorted])?;
    let state = b.renew(state)?;
    b.jump(passes, vec![state]);
    b.enter(done);
    let current = b.unstate(context, params[0], 2)?;
    let sorted = b.end_scope(current[1])?;
    if matches!(
        recipe.operation,
        HelperOperation::Collection(CollectionOp::SortAscending | CollectionOp::SortDescending)
    ) {
        let layout = context.list(b.function.result_type)?;
        let empty = b.case(layout.ty, 0, None)?;
        let rows = loops::fold(context, b, sorted, &[empty], |b, pair, acc| {
            let row = b.field(context, pair, 1)?;
            Ok(vec![b.cons(layout, row, acc[0])?])
        })?[0];
        loops::reverse(context, b, rows)
    } else {
        Ok(sorted)
    }
}

fn split(
    context: &Context<'_>,
    b: &mut Builder,
    input: Register,
    count: Register,
) -> Result<(Register, Register)> {
    let layout = context.list(b.ty(input))?;
    let state_ty = context.carrier(&CarrierShape::state(&[Type::Int, layout.ty, layout.ty])?)?;
    let result_ty = context.carrier(&CarrierShape::state(&[layout.ty, layout.ty])?)?;
    let zero = b.integer(0)?;
    let one = b.integer(1)?;
    b.begin_scope()?;
    let empty = b.case(layout.ty, 0, None)?;
    let initial = b.state(context, &[count, input, empty])?;
    let (scan, params) = b.block(&[state_ty])?;
    let (test_empty, _) = b.block(&[])?;
    let (item, _) = b.block(&[])?;
    let (done, _) = b.block(&[])?;
    b.jump(scan, vec![initial]);
    b.enter(scan);
    b.tick()?;
    let state = b.unstate(context, params[0], 3)?;
    let available = b.compare(Comparison::Greater, state[0], zero)?;
    b.branch(available, test_empty, done);
    b.enter(test_empty);
    let empty = b.is_case(state[1], 0)?;
    b.branch(empty, done, item);
    b.enter(item);
    let (head, tail) = b.uncons(context, state[1])?;
    let left = b.emit(Type::Int, Operation::Subtract(state[0], one))?;
    let prefix = b.cons(layout, head, state[2])?;
    let state = b.state(context, &[left, tail, prefix])?;
    let state = b.renew(state)?;
    b.jump(scan, vec![state]);
    b.enter(done);
    let state = b.unstate(context, params[0], 3)?;
    let prefix = loops::reverse(context, b, state[2])?;
    let result = b.record(result_ty, vec![prefix, state[1]])?;
    let result = b.end_scope(result)?;
    Ok((b.field(context, result, 0)?, b.field(context, result, 1)?))
}
fn pass(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    input: Register,
    width: Register,
    strategy: Strategy,
) -> Result<Register> {
    let layout = context.list(b.ty(input))?;
    let state_ty = context.carrier(&CarrierShape::state(&[layout.ty, layout.ty])?)?;
    b.begin_scope()?;
    let empty = b.case(layout.ty, 0, None)?;
    let initial = b.state(context, &[input, empty])?;
    let (scan, params) = b.block(&[state_ty])?;
    let (item, _) = b.block(&[])?;
    let (done, _) = b.block(&[])?;
    b.jump(scan, vec![initial]);
    b.enter(scan);
    b.tick()?;
    let state = b.unstate(context, params[0], 2)?;
    let empty = b.is_case(state[0], 0)?;
    b.branch(empty, done, item);
    b.enter(item);
    let (left, remaining) = split(context, b, state[0], width)?;
    let (right, remaining) = split(context, b, remaining, width)?;
    let merged = merge(context, bindings, b, left, right, strategy)?;
    let output = loops::reverse_append(context, b, merged, state[1])?;
    let next_state = b.state(context, &[remaining, output])?;
    let next_state = b.renew(next_state)?;
    b.jump(scan, vec![next_state]);
    b.enter(done);
    let output = loops::reverse(context, b, state[1])?;
    b.end_scope(output)
}
fn merge(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    left: Register,
    right: Register,
    strategy: Strategy,
) -> Result<Register> {
    let layout = context.list(b.ty(left))?;
    let state_ty = context.carrier(&CarrierShape::state(&[layout.ty, layout.ty, layout.ty])?)?;
    let function = bindings.helper(&comparison_recipe(context, strategy.plan)?)?;
    let zero = b.integer(0)?;
    b.begin_scope()?;
    let empty = b.case(layout.ty, 0, None)?;
    let initial = b.state(context, &[left, right, empty])?;
    let (scan, params) = b.block(&[state_ty])?;
    let (left_empty, _) = b.block(&[])?;
    let (right_test, _) = b.block(&[])?;
    let (right_empty, _) = b.block(&[])?;
    let (compare, _) = b.block(&[])?;
    let (take_left, _) = b.block(&[])?;
    let (take_right, _) = b.block(&[])?;
    let (next, states) = b.block(&[state_ty])?;
    let (done, outputs) = b.block(&[layout.ty])?;
    b.jump(scan, vec![initial]);
    b.enter(scan);
    b.tick()?;
    let state = b.unstate(context, params[0], 3)?;
    let empty = b.is_case(state[0], 0)?;
    b.branch(empty, left_empty, right_test);
    b.enter(left_empty);
    let result = loops::reverse_append(context, b, state[2], state[1])?;
    b.jump(done, vec![result]);
    b.enter(right_test);
    let empty = b.is_case(state[1], 0)?;
    b.branch(empty, right_empty, compare);
    b.enter(right_empty);
    let result = loops::reverse_append(context, b, state[2], state[0])?;
    b.jump(done, vec![result]);
    b.enter(compare);
    let (lh, lt) = b.uncons(context, state[0])?;
    let (rh, rt) = b.uncons(context, state[1])?;
    let lk = if strategy.project_key {
        b.field(context, lh, 0)?
    } else {
        lh
    };
    let rk = if strategy.project_key {
        b.field(context, rh, 0)?
    } else {
        rh
    };
    b.tick()?;
    let order = b.call(function, vec![lk, rk], Type::Int)?;
    let choose_left = b.compare(
        if strategy.descending {
            Comparison::GreaterEqual
        } else {
            Comparison::LessEqual
        },
        order,
        zero,
    )?;
    b.branch(choose_left, take_left, take_right);
    b.enter(take_left);
    let output = b.cons(layout, lh, state[2])?;
    let result = b.state(context, &[lt, state[1], output])?;
    b.jump(next, vec![result]);
    b.enter(take_right);
    let output = b.cons(layout, rh, state[2])?;
    let result = b.state(context, &[state[0], rt, output])?;
    b.jump(next, vec![result]);
    b.enter(next);
    let state = b.renew(states[0])?;
    b.jump(scan, vec![state]);
    b.enter(done);
    b.end_scope(outputs[0])
}
