use super::*;
use super::{builder::Builder, loops};
use crate::{Operation, Register};

pub fn compared(
    context: &Context<'_>,
    operation: CollectionOp,
    args: &[Type],
) -> Result<Option<(Type, ComparisonCapability)>> {
    use CollectionOp::*;
    use ComparisonCapability::{Equality, Order};
    // An operation without arguments compares nothing (Design 112: the
    // I/O test registration's `revoke memory adapters` takes none).
    let Some(&a) = args.first() else {
        return Ok(None);
    };
    Ok(match operation {
        SetFromList => Some((context.list(a)?.element, Equality)),
        DictionaryFromPairs | CheckedDictionary | Group | Unique | SortAscending
        | SortDescending => Some((
            context.pair(context.list(a)?.element)?.0,
            if matches!(operation, SortAscending | SortDescending) {
                Order
            } else {
                Equality
            },
        )),
        SetUnion | SetIntersection | SetDifference => {
            Some((context.list(context.field(a, 0)?)?.element, Equality))
        }
        Contains | DictionaryLookup => Some((a, Equality)),
        OrderedValues => Some((context.list(context.field(a, 0)?)?.element, Order)),
        OrderedEntries => Some((
            context.pair(context.list(context.field(a, 0)?)?.element)?.0,
            Order,
        )),
        _ => None,
    })
}
pub(super) fn requirements(
    context: &Context<'_>,
    recipe: &HelperRecipe,
    operation: CollectionOp,
) -> Result<Requirements> {
    if recipe.types.len() != operation.arity() + 1 || recipe.plans.len() != 1 {
        return Err(TemplateError::Recipe);
    }
    let parameters = &recipe.types[..operation.arity()];
    let result = recipe.types[operation.arity()];
    let (compared, capability) =
        compared(context, operation, parameters)?.ok_or(TemplateError::Recipe)?;
    let plan = context.plan(recipe.plans[0])?;
    if plan.ty != compared || plan.capability != capability || matches!(plan.kind, PlanKind::None) {
        return Err(TemplateError::Plan);
    }
    let mut needs = Requirements {
        parameters: parameters.to_vec(),
        result,
        helpers: vec![comparison_recipe(context, recipe.plans[0])?],
        carriers: vec![],
    };
    use CollectionOp::*;
    match operation {
        Contains => {
            if result != Type::Bool
                || context.role(parameters[1])? != TypeRole::Set
                || context.list(context.field(parameters[1], 0)?)?.element != parameters[0]
            {
                return Err(TemplateError::Shape);
            }
        }
        DictionaryLookup => {
            if context.role(parameters[1])? != TypeRole::Dictionary
                || context.role(result)? != TypeRole::Option
            {
                return Err(TemplateError::Shape);
            }
            let (key, value) =
                context.pair(context.list(context.field(parameters[1], 0)?)?.element)?;
            if key != parameters[0] || context.payload(result, 0)? != value {
                return Err(TemplateError::Shape);
            }
        }
        SetFromList => {
            if context.role(result)? != TypeRole::Set || context.field(result, 0)? != parameters[0]
            {
                return Err(TemplateError::Shape);
            }
            loops::state(&mut needs, &[parameters[0], parameters[0]])?;
        }
        SetUnion | SetIntersection | SetDifference => {
            if context.role(parameters[0])? != TypeRole::Set
                || parameters[0] != parameters[1]
                || result != parameters[0]
            {
                return Err(TemplateError::Shape);
            }
            let list = context.field(result, 0)?;
            loops::state(&mut needs, &[list, list])?;
        }
        DictionaryFromPairs | CheckedDictionary => {
            let dictionary = if operation == CheckedDictionary {
                if context.role(result)? != TypeRole::Outcome {
                    return Err(TemplateError::Shape);
                }
                context.payload(result, 0)?
            } else {
                result
            };
            if context.role(dictionary)? != TypeRole::Dictionary
                || context.field(dictionary, 0)? != parameters[0]
            {
                return Err(TemplateError::Shape);
            }
            if operation == CheckedDictionary {
                let issue = context.payload(result, 1)?;
                if context.role(issue)? != TypeRole::DuplicateKey
                    || context.field(issue, 0)? != compared
                {
                    return Err(TemplateError::Shape);
                }
            }
            loops::state(&mut needs, &[parameters[0], parameters[0]])?;
        }
        Unique => {
            let (_, row) = context.pair(context.list(parameters[0])?.element)?;
            if context.list(result)?.element != row {
                return Err(TemplateError::Shape);
            }
            let keys = CarrierShape::list(CarrierShape::Existing(compared));
            needs.carriers.push(keys.clone());
            needs.carriers.push(CarrierShape::pair(
                CarrierShape::Existing(parameters[0]),
                CarrierShape::pair(keys.clone(), CarrierShape::Existing(result)),
            ));
            needs.carriers.push(CarrierShape::pair(
                keys.clone(),
                CarrierShape::Existing(result),
            ));
            needs.carriers.push(CarrierShape::pair(keys.clone(), keys));
            loops::state(&mut needs, &[result, result])?;
        }
        Group => {
            let (_, row) = context.pair(context.list(parameters[0])?.element)?;
            let group = context.list(result)?.element;
            if context.role(group)? != TypeRole::Group
                || context.field(group, 0)? != compared
                || context.list(context.field(group, 1)?)?.element != row
            {
                return Err(TemplateError::Shape);
            }
            let rows = context.field(group, 1)?;
            loops::state(&mut needs, &[parameters[0], result])?;
            loops::state(&mut needs, &[result, result])?;
            loops::state(&mut needs, &[rows, rows])?;
        }
        OrderedValues | OrderedEntries | SortAscending | SortDescending => {
            sort::requirements(context, recipe, &mut needs)?
        }
        _ => return Err(TemplateError::Recipe),
    }
    Ok(needs)
}

pub(super) fn emit(
    context: &Context<'_>,
    bindings: &Bindings,
    recipe: &HelperRecipe,
    operation: CollectionOp,
    b: &mut Builder,
) -> Result<()> {
    let plan = recipe.plans[0];
    use CollectionOp::*;
    let result = match operation {
        Contains => {
            let values = b.field(context, b.arg(1), 0)?;
            loops::contains(context, bindings, b, values, b.arg(0), plan, true)?
        }
        DictionaryLookup => lookup(context, bindings, b, plan)?,
        SetFromList => {
            let input = b.arg(0);
            let layout = context.list(b.ty(input))?;
            let empty = b.case(layout.ty, 0, None)?;
            let output = loops::fold(context, b, input, &[empty], |b, candidate, acc| {
                let prior = loops::reverse(context, b, acc[0])?;
                let found = loops::contains(context, bindings, b, prior, candidate, plan, true)?;
                Ok(vec![loops::choose(
                    b,
                    found,
                    layout.ty,
                    |_| Ok(acc[0]),
                    |b| b.cons(layout, candidate, acc[0]),
                )?])
            })?[0];
            let values = loops::reverse(context, b, output)?;
            b.record(b.function.result_type, vec![values])?
        }
        SetUnion | SetIntersection | SetDifference => {
            set_operation(context, bindings, b, plan, operation)?
        }
        DictionaryFromPairs => dictionary(context, bindings, b, plan)?,
        CheckedDictionary => return checked_dictionary(context, bindings, b, plan),
        Unique => unique(context, bindings, b, plan)?,
        Group => group(context, bindings, b, plan)?,
        OrderedValues | OrderedEntries | SortAscending | SortDescending => {
            sort::emit(context, bindings, recipe, b)?
        }
        _ => return Err(TemplateError::Recipe),
    };
    b.done(result)
}
fn lookup(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    plan: PlanId,
) -> Result<Register> {
    let values = b.field(context, b.arg(1), 0)?;
    let needle = b.arg(0);
    let function = bindings.helper(&comparison_recipe(context, plan)?)?;
    let found = loops::find(context, b, values, |b, pair| {
        let key = b.field(context, pair, 0)?;
        b.call(function, vec![key, needle], Type::Bool)
    })?;
    let empty = b.is_case(found, 0)?;
    let result = b.function.result_type;
    loops::choose(
        b,
        empty,
        result,
        |b| b.case(result, 1, None),
        |b| {
            let (pair, _) = b.uncons(context, found)?;
            let value = b.field(context, pair, 1)?;
            b.case(result, 0, Some(value))
        },
    )
}
fn set_operation(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    plan: PlanId,
    operation: CollectionOp,
) -> Result<Register> {
    let left = b.field(context, b.arg(0), 0)?;
    let right = b.field(context, b.arg(1), 0)?;
    let layout = context.list(b.ty(left))?;
    let empty = b.case(layout.ty, 0, None)?;
    let reversed = loops::fold(context, b, left, &[empty], |b, item, acc| {
        // Union performs this same scan, preserving the established key-call order.
        let found = loops::contains(context, bindings, b, right, item, plan, true)?;
        let keep = match operation {
            CollectionOp::SetUnion => b.boolean(true)?,
            CollectionOp::SetIntersection => found,
            CollectionOp::SetDifference => b.emit(Type::Bool, Operation::Not(found))?,
            _ => return Err(TemplateError::Recipe),
        };
        Ok(vec![loops::choose(
            b,
            keep,
            layout.ty,
            |b| b.cons(layout, item, acc[0]),
            |_| Ok(acc[0]),
        )?])
    })?[0];
    let reversed = if operation == CollectionOp::SetUnion {
        loops::fold(context, b, right, &[reversed], |b, item, acc| {
            let prior = loops::reverse(context, b, acc[0])?;
            let found = loops::contains(context, bindings, b, prior, item, plan, true)?;
            Ok(vec![loops::choose(
                b,
                found,
                layout.ty,
                |_| Ok(acc[0]),
                |b| b.cons(layout, item, acc[0]),
            )?])
        })?[0]
    } else {
        reversed
    };
    let values = loops::reverse(context, b, reversed)?;
    b.record(b.function.result_type, vec![values])
}

/// Replace the first matching item in place, or append when absent. A prefix is
/// rooted in reverse order while candidates are visited in encounter order.
fn replace_or_append<P, F>(
    context: &Context<'_>,
    b: &mut Builder,
    input: Register,
    new: Register,
    mut predicate: P,
    mut replace: F,
) -> Result<Register>
where
    P: FnMut(&mut Builder, Register) -> Result<Register>,
    F: FnMut(&mut Builder, Register) -> Result<Register>,
{
    let layout = context.list(b.ty(input))?;
    let state_ty = context.carrier(&CarrierShape::state(&[layout.ty, layout.ty])?)?;
    b.begin_scope()?;
    let empty = b.case(layout.ty, 0, None)?;
    let initial = b.state(context, &[input, empty])?;
    let (scan, params) = b.block(&[state_ty])?;
    let (missing, _) = b.block(&[])?;
    let (item, _) = b.block(&[])?;
    let (matched, _) = b.block(&[])?;
    let (next, _) = b.block(&[])?;
    let (done, results) = b.block(&[layout.ty])?;
    b.jump(scan, vec![initial]);
    b.enter(scan);
    b.tick()?;
    let current = b.unstate(context, params[0], 2)?;
    let test = b.is_case(current[0], 0)?;
    b.branch(test, missing, item);
    b.enter(missing);
    let tail = b.cons(layout, new, current[0])?;
    let result = loops::reverse_append(context, b, current[1], tail)?;
    b.jump(done, vec![result]);
    b.enter(item);
    let (head, tail) = b.uncons(context, current[0])?;
    b.tick()?;
    let test = predicate(b, head)?;
    b.branch(test, matched, next);
    b.enter(matched);
    let updated = replace(b, head)?;
    let updated_tail = b.cons(layout, updated, tail)?;
    let result = loops::reverse_append(context, b, current[1], updated_tail)?;
    b.jump(done, vec![result]);
    b.enter(next);
    let prefix = b.cons(layout, head, current[1])?;
    let state = b.state(context, &[tail, prefix])?;
    let state = b.renew(state)?;
    b.jump(scan, vec![state]);
    b.enter(done);
    b.end_scope(results[0])
}
fn dictionary(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    plan: PlanId,
) -> Result<Register> {
    let input = b.arg(0);
    let list = b.ty(input);
    let empty = b.case(list, 0, None)?;
    let function = bindings.helper(&comparison_recipe(context, plan)?)?;
    let output = loops::fold(context, b, input, &[empty], |b, pair, acc| {
        let new_key = b.field(context, pair, 0)?;
        Ok(vec![replace_or_append(
            context,
            b,
            acc[0],
            pair,
            |b, old| {
                let key = b.field(context, old, 0)?;
                b.call(function, vec![new_key, key], Type::Bool)
            },
            |_, _| Ok(pair),
        )?])
    })?[0];
    b.record(b.function.result_type, vec![output])
}
fn checked_dictionary(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    plan: PlanId,
) -> Result<()> {
    let input = b.arg(0);
    let list = b.ty(input);
    let result_ty = b.function.result_type;
    let dictionary_ty = context.payload(result_ty, 0)?;
    let issue_ty = context.payload(result_ty, 1)?;
    let layout = context.list(list)?;
    let state_ty = context.carrier(&CarrierShape::state(&[list, list])?)?;
    let function = bindings.helper(&comparison_recipe(context, plan)?)?;
    b.begin_scope()?;
    let empty = b.case(list, 0, None)?;
    let initial = b.state(context, &[input, empty])?;
    let (scan, params) = b.block(&[state_ty])?;
    let (success, _) = b.block(&[])?;
    let (item, _) = b.block(&[])?;
    let (duplicate, _) = b.block(&[])?;
    let (next, _) = b.block(&[])?;
    b.jump(scan, vec![initial]);
    b.enter(scan);
    b.tick()?;
    let current = b.unstate(context, params[0], 2)?;
    let test = b.is_case(current[0], 0)?;
    b.branch(test, success, item);
    b.enter(success);
    let values = loops::reverse(context, b, current[1])?;
    let dictionary = b.record(dictionary_ty, vec![values])?;
    let result = b.case(result_ty, 0, Some(dictionary))?;
    let result = b.end_scope(result)?;
    b.done(result)?;
    b.enter(item);
    let (pair, tail) = b.uncons(context, current[0])?;
    let key = b.field(context, pair, 0)?;
    let prior = loops::reverse(context, b, current[1])?;
    let found = loops::find(context, b, prior, |b, old| {
        let old_key = b.field(context, old, 0)?;
        b.call(function, vec![key, old_key], Type::Bool)
    })?;
    let test = b.is_case(found, 0)?;
    b.branch(test, next, duplicate);
    b.enter(duplicate);
    let issue = b.record(issue_ty, vec![key])?;
    let result = b.case(result_ty, 1, Some(issue))?;
    let result = b.end_scope(result)?;
    b.done(result)?;
    b.enter(next);
    let output = b.cons(layout, pair, current[1])?;
    let state = b.state(context, &[tail, output])?;
    let state = b.renew(state)?;
    b.jump(scan, vec![state]);
    Ok(())
}
fn unique(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    plan: PlanId,
) -> Result<Register> {
    let key = context.plan(plan)?.ty;
    let keys = context.carrier(&CarrierShape::list(CarrierShape::Existing(key)))?;
    let key_layout = context.list(keys)?;
    let rows = context.list(b.function.result_type)?;
    let empty_keys = b.case(keys, 0, None)?;
    let empty_rows = b.case(rows.ty, 0, None)?;
    let output = loops::fold(
        context,
        b,
        b.arg(0),
        &[empty_keys, empty_rows],
        |b, pair, acc| {
            let key = b.field(context, pair, 0)?;
            let row = b.field(context, pair, 1)?;
            let prior = loops::reverse(context, b, acc[0])?;
            let found = loops::contains(context, bindings, b, prior, key, plan, true)?;
            let state_ty = context.carrier(&CarrierShape::state(&[keys, rows.ty])?)?;
            let state = loops::choose(
                b,
                found,
                state_ty,
                |b| b.state(context, acc),
                |b| {
                    let new_keys = b.cons(key_layout, key, acc[0])?;
                    let new_rows = b.cons(rows, row, acc[1])?;
                    b.state(context, &[new_keys, new_rows])
                },
            )?;
            b.unstate(context, state, 2)
        },
    )?;
    loops::reverse(context, b, output[1])
}
fn group(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    plan: PlanId,
) -> Result<Register> {
    let groups = context.list(b.function.result_type)?;
    let rows = context.list(context.field(groups.element, 1)?)?;
    let empty = b.case(groups.ty, 0, None)?;
    let function = bindings.helper(&comparison_recipe(context, plan)?)?;
    Ok(loops::fold(context, b, b.arg(0), &[empty], |b, pair, acc| {
        let key = b.field(context, pair, 0)?;
        let row = b.field(context, pair, 1)?;
        let empty = b.case(rows.ty, 0, None)?;
        let singleton = b.cons(rows, row, empty)?;
        let new = b.record(groups.element, vec![key, singleton])?;
        Ok(vec![replace_or_append(
            context,
            b,
            acc[0],
            new,
            |b, prior| {
                let old_key = b.field(context, prior, 0)?;
                b.call(function, vec![key, old_key], Type::Bool)
            },
            |b, prior| {
                let first_key = b.field(context, prior, 0)?;
                let values = b.field(context, prior, 1)?;
                let reversed = loops::reverse(context, b, values)?;
                let values = loops::reverse_append(context, b, reversed, singleton)?;
                b.record(groups.element, vec![first_key, values])
            },
        )?])
    })?[0])
}

pub(super) fn unordered_requirements(
    context: &Context<'_>,
    plan: &ComparisonPlan,
    needs: &mut Requirements,
) -> Result<()> {
    let PlanKind::Structural { children, rule } = &plan.kind else {
        return Err(TemplateError::Plan);
    };
    if !matches!(rule, ContainerRule::Set | ContainerRule::Dictionary)
        || children.len()
            != if *rule == ContainerRule::Dictionary {
                2
            } else {
                1
            }
    {
        return Err(TemplateError::Plan);
    }
    let list = context.field(plan.ty, 0)?;
    context.list(list)?;
    let used = CarrierShape::list(CarrierShape::Existing(Type::Int));
    needs.carriers.push(used.clone());
    needs
        .carriers
        .push(CarrierShape::pair(CarrierShape::Existing(list), used));
    loops::state(needs, &[list, Type::Int])?;
    let int = comparison_recipe(
        context,
        context.plan_for(Type::Int, ComparisonCapability::Equality)?,
    )?;
    if !needs.helpers.contains(&int) {
        needs.helpers.push(int);
    }
    Ok(())
}
pub(super) fn unordered(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    plan: &ComparisonPlan,
) -> Result<()> {
    let PlanKind::Structural { children, rule } = &plan.kind else {
        return Err(TemplateError::Plan);
    };
    if !matches!(rule, ContainerRule::Set | ContainerRule::Dictionary) {
        return Err(TemplateError::Plan);
    }
    let left = b.field(context, b.arg(0), 0)?;
    let right = b.field(context, b.arg(1), 0)?;
    let list = b.ty(left);
    let zero = b.integer(0)?;
    let one = b.integer(1)?;
    b.tick()?;
    let left_count = loops::fold(context, b, left, &[zero], |b, _, acc| {
        Ok(vec![b.emit(Type::Int, Operation::Add(acc[0], one))?])
    })?[0];
    let right_count = loops::fold(context, b, right, &[zero], |b, _, acc| {
        Ok(vec![b.emit(Type::Int, Operation::Add(acc[0], one))?])
    })?[0];
    let (same_size, _) = b.block(&[])?;
    let (different_size, _) = b.block(&[])?;
    let same = b.compare(crate::Comparison::Equal, left_count, right_count)?;
    b.branch(same, same_size, different_size);
    b.enter(different_size);
    let value = b.boolean(false)?;
    b.done(value)?;
    b.enter(same_size);
    let used_ty = context.carrier(&CarrierShape::list(CarrierShape::Existing(Type::Int)))?;
    let used_layout = context.list(used_ty)?;
    let state_ty = context.carrier(&CarrierShape::state(&[list, used_ty])?)?;
    b.begin_scope()?;
    let used = b.case(used_ty, 0, None)?;
    let initial = b.state(context, &[left, used])?;
    let (scan, params) = b.block(&[state_ty])?;
    let (done, _) = b.block(&[])?;
    let (item, _) = b.block(&[])?;
    let (failed, _) = b.block(&[])?;
    let (matched, _) = b.block(&[])?;
    b.jump(scan, vec![initial]);
    b.enter(scan);
    b.tick()?;
    let state = b.unstate(context, params[0], 2)?;
    let empty = b.is_case(state[0], 0)?;
    b.branch(empty, done, item);
    b.enter(done);
    let value = b.boolean(true)?;
    let value = b.end_scope(value)?;
    b.done(value)?;
    b.enter(item);
    let (head, tail) = b.uncons(context, state[0])?;
    let found = unused_match(context, bindings, b, head, right, state[1], children)?;
    let missing = b.compare(crate::Comparison::Less, found, zero)?;
    b.branch(missing, failed, matched);
    b.enter(failed);
    let value = b.boolean(false)?;
    let value = b.end_scope(value)?;
    b.done(value)?;
    b.enter(matched);
    let used = b.cons(used_layout, found, state[1])?;
    let next = b.state(context, &[tail, used])?;
    let next = b.renew(next)?;
    b.jump(scan, vec![next]);
    Ok(())
}
fn unused_match(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    item: Register,
    input: Register,
    used: Register,
    children: &[PlanId],
) -> Result<Register> {
    let dictionary = children.len() == 2;
    let list = b.ty(input);
    let state_ty = context.carrier(&CarrierShape::state(&[list, Type::Int])?)?;
    let equal = bindings.helper(&comparison_recipe(context, children[0])?)?;
    let int_plan = context.plan_for(Type::Int, ComparisonCapability::Equality)?;
    let zero = b.integer(0)?;
    let one = b.integer(1)?;
    let missing = b.integer(-1)?;
    b.begin_scope()?;
    let initial = b.state(context, &[input, zero])?;
    let (scan, params) = b.block(&[state_ty])?;
    let (empty, _) = b.block(&[])?;
    let (candidate, _) = b.block(&[])?;
    let (compare, _) = b.block(&[])?;
    let (next, _) = b.block(&[])?;
    let (matched, _) = b.block(&[])?;
    let (done, result) = b.block(&[Type::Int])?;
    b.jump(scan, vec![initial]);
    b.enter(scan);
    b.tick()?;
    let state = b.unstate(context, params[0], 2)?;
    let test = b.is_case(state[0], 0)?;
    b.branch(test, empty, candidate);
    b.enter(empty);
    b.jump(done, vec![missing]);
    b.enter(candidate);
    let (other, tail) = b.uncons(context, state[0])?;
    let already_used = loops::contains(context, bindings, b, used, state[1], int_plan, true)?;
    b.branch(already_used, next, compare);
    b.enter(compare);
    b.tick()?;
    let left = if dictionary {
        b.field(context, item, 0)?
    } else {
        item
    };
    let right = if dictionary {
        b.field(context, other, 0)?
    } else {
        other
    };
    let same = b.call(equal, vec![left, right], Type::Bool)?;
    b.branch(same, matched, next);
    b.enter(matched);
    if dictionary {
        let value_equal = bindings.helper(&comparison_recipe(context, children[1])?)?;
        let left = b.field(context, item, 1)?;
        let right = b.field(context, other, 1)?;
        let same = b.call(value_equal, vec![left, right], Type::Bool)?;
        let result = loops::choose(b, same, Type::Int, |_| Ok(state[1]), |_| Ok(missing))?;
        b.jump(done, vec![result]);
    } else {
        b.jump(done, vec![state[1]]);
    }
    b.enter(next);
    let index = b.emit(Type::Int, Operation::Add(state[1], one))?;
    let state = b.state(context, &[tail, index])?;
    let state = b.renew(state)?;
    b.jump(scan, vec![state]);
    b.enter(done);
    b.end_scope(result[0])
}
