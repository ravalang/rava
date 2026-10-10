use super::builder::Builder;
use super::*;
use crate::{Comparison, Operation, Register};

pub(super) fn requirements(context: &Context<'_>, recipe: &HelperRecipe) -> Result<Requirements> {
    if recipe.types.len() != 1 || recipe.plans.len() != 1 {
        return Err(TemplateError::Recipe);
    }
    let plan = context.plan(recipe.plans[0])?;
    let capability = match recipe.operation {
        HelperOperation::Equality => ComparisonCapability::Equality,
        HelperOperation::Order => ComparisonCapability::Order,
        _ => return Err(TemplateError::Recipe),
    };
    if plan.ty != recipe.types[0] || plan.capability != capability {
        return Err(TemplateError::Plan);
    }
    let mut result = Requirements {
        parameters: vec![plan.ty; 2],
        result: if capability == ComparisonCapability::Equality {
            Type::Bool
        } else {
            Type::Int
        },
        helpers: vec![],
        carriers: vec![],
    };
    match &plan.kind {
        PlanKind::None => return Err(TemplateError::Plan),
        PlanKind::Legacy => {}
        PlanKind::SelectedKey { result_plan, .. } => result
            .helpers
            .push(comparison_recipe(context, *result_plan)?),
        PlanKind::Structural { children, rule } => {
            if capability != ComparisonCapability::Equality {
                return Err(TemplateError::Plan);
            }
            for child in children {
                let recipe = comparison_recipe(context, *child)?;
                if !result.helpers.contains(&recipe) {
                    result.helpers.push(recipe);
                }
            }
            match rule {
                ContainerRule::List => result
                    .carriers
                    .push(CarrierShape::state(&[plan.ty, plan.ty])?),
                ContainerRule::Set | ContainerRule::Dictionary => {
                    collections::unordered_requirements(context, plan, &mut result)?
                }
                _ => {}
            }
        }
    }
    Ok(result)
}
pub(super) fn emit(
    context: &Context<'_>,
    bindings: &Bindings,
    recipe: &HelperRecipe,
    b: &mut Builder,
) -> Result<()> {
    let plan = context.plan(recipe.plans[0])?;
    let left = b.arg(0);
    let right = b.arg(1);
    match &plan.kind {
        PlanKind::None => Err(TemplateError::Plan),
        PlanKind::Legacy => {
            if plan.capability == ComparisonCapability::Equality {
                let value = b.compare(Comparison::Equal, left, right)?;
                b.done(value)
            } else {
                let left = ordered_leaf(context, b, left)?;
                let right = ordered_leaf(context, b, right)?;
                legacy_order(b, left, right)
            }
        }
        PlanKind::SelectedKey {
            function,
            result,
            result_plan,
            ..
        } => {
            b.tick()?;
            let left_key = b.call(*function, vec![left], *result)?;
            let right_key = b.call(*function, vec![right], *result)?;
            let child = comparison_recipe(context, *result_plan)?;
            let value = b.call(
                bindings.helper(&child)?,
                vec![left_key, right_key],
                b.function.result_type,
            )?;
            b.done(value)
        }
        PlanKind::Structural { children, rule } => match rule {
            ContainerRule::Record => record(context, bindings, b, plan.ty, children),
            ContainerRule::Variant => variant(context, bindings, b, plan.ty, children),
            ContainerRule::List => list(context, bindings, b, plan.ty, children),
            ContainerRule::Set | ContainerRule::Dictionary => {
                collections::unordered(context, bindings, b, plan)
            }
        },
    }
}
fn ordered_leaf(context: &Context<'_>, b: &mut Builder, value: Register) -> Result<Register> {
    let ty = b.ty(value);
    if crate::supports_order(ty, context.variants) {
        return Ok(value);
    }
    b.tick()?;
    match context.role(ty)? {
        TypeRole::Nat => b.field(context, value, 0),
        TypeRole::Index | TypeRole::Position => {
            let nat = b.field(context, value, 0)?;
            b.field(context, nat, 0)
        }
        TypeRole::RuntimeOpaque => {
            // Plan admission validates the exact Instant/Duration catalog identity.
            let meta = context
                .metadata
                .iter()
                .find(|m| m.ty == ty)
                .ok_or(TemplateError::Shape)?;
            if meta.nominal.as_ref().is_none_or(|n| !matches!(n.declaration.name.as_slice(), [name] if name == "Instant" || name == "Duration")) { return Err(TemplateError::Plan); }
            b.emit(
                Type::Int,
                Operation::Collection {
                    operation: CollectionOp::TemporalNanos,
                    arguments: vec![value],
                },
            )
        }
        _ => Err(TemplateError::Plan),
    }
}
fn legacy_order(b: &mut Builder, left: Register, right: Register) -> Result<()> {
    let (less, _) = b.block(&[])?;
    let (rest, _) = b.block(&[])?;
    let (same, _) = b.block(&[])?;
    let (greater, _) = b.block(&[])?;
    let test = b.compare(Comparison::Less, left, right)?;
    b.branch(test, less, rest);
    b.enter(less);
    let value = b.integer(-1)?;
    b.done(value)?;
    b.enter(rest);
    let test = b.compare(Comparison::Equal, left, right)?;
    b.branch(test, same, greater);
    b.enter(same);
    let value = b.integer(0)?;
    b.done(value)?;
    b.enter(greater);
    let value = b.integer(1)?;
    b.done(value)
}
fn child(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    plan: PlanId,
    left: Register,
    right: Register,
) -> Result<Register> {
    b.call(
        bindings.helper(&comparison_recipe(context, plan)?)?,
        vec![left, right],
        Type::Bool,
    )
}
fn record(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    ty: Type,
    children: &[PlanId],
) -> Result<()> {
    let Type::Record(id) = ty else {
        return Err(TemplateError::Shape);
    };
    if context
        .records
        .get(id.0)
        .ok_or(TemplateError::Shape)?
        .fields
        .len()
        != children.len()
    {
        return Err(TemplateError::Plan);
    }
    b.tick()?;
    if children.is_empty() {
        let value = b.boolean(true)?;
        return b.done(value);
    }
    let (unequal, _) = b.block(&[])?;
    for (field, plan) in children.iter().enumerate() {
        let left = b.field(context, b.arg(0), field)?;
        let right = b.field(context, b.arg(1), field)?;
        let equal = child(context, bindings, b, *plan, left, right)?;
        let (next, _) = b.block(&[])?;
        b.branch(equal, next, unequal);
        b.enter(next);
    }
    let equal = b.boolean(true)?;
    b.done(equal)?;
    b.enter(unequal);
    let unequal = b.boolean(false)?;
    b.done(unequal)
}
fn variant(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    ty: Type,
    children: &[PlanId],
) -> Result<()> {
    let Type::Variant(id) = ty else {
        return Err(TemplateError::Shape);
    };
    let cases = &context
        .variants
        .get(id.0)
        .ok_or(TemplateError::Shape)?
        .cases;
    if cases.is_empty() || cases.iter().filter(|c| c.payload.is_some()).count() != children.len() {
        return Err(TemplateError::Plan);
    }
    b.tick()?;
    let unequal = if cases.iter().any(|c| c.payload.is_some()) {
        Some(b.block(&[])?.0)
    } else {
        None
    };
    let mut payload_index = 0;
    for (case, layout) in cases.iter().enumerate() {
        let (selected, _) = b.block(&[])?;
        if case + 1 == cases.len() {
            b.jump(selected, vec![]);
        } else {
            let (next, _) = b.block(&[])?;
            let test = b.is_case(b.arg(0), case)?;
            b.branch(test, selected, next);
            b.enter(next);
        }
        let resume = if case + 1 == cases.len() {
            None
        } else {
            Some(b.function.blocks.len() - 1)
        };
        b.enter(selected);
        let same_case = b.is_case(b.arg(1), case)?;
        if layout.payload.is_some() {
            let (payload, _) = b.block(&[])?;
            b.branch(same_case, payload, unequal.ok_or(TemplateError::Plan)?);
            b.enter(payload);
            let left = b.payload(context, b.arg(0), case)?;
            let right = b.payload(context, b.arg(1), case)?;
            let value = child(context, bindings, b, children[payload_index], left, right)?;
            payload_index += 1;
            b.done(value)?;
        } else {
            b.done(same_case)?;
        }
        if let Some(next) = resume {
            b.enter(crate::BlockId(next));
        }
    }
    if let Some(unequal) = unequal {
        b.enter(unequal);
        let value = b.boolean(false)?;
        b.done(value)?;
    }
    Ok(())
}
fn list(
    context: &Context<'_>,
    bindings: &Bindings,
    b: &mut Builder,
    ty: Type,
    children: &[PlanId],
) -> Result<()> {
    if children.len() != 1 {
        return Err(TemplateError::Plan);
    }
    context.list(ty)?;
    let state_ty = context.carrier(&CarrierShape::state(&[ty, ty])?)?;
    b.begin_scope()?;
    let state = b.state(context, &[b.arg(0), b.arg(1)])?;
    let (loop_block, parameters) = b.block(&[state_ty])?;
    let (empty, _) = b.block(&[])?;
    let (left_nonempty, _) = b.block(&[])?;
    let (pair, _) = b.block(&[])?;
    let (unequal, _) = b.block(&[])?;
    let (next, _) = b.block(&[])?;
    b.jump(loop_block, vec![state]);
    b.enter(loop_block);
    b.tick()?;
    let values = b.unstate(context, parameters[0], 2)?;
    let test = b.is_case(values[0], 0)?;
    b.branch(test, empty, left_nonempty);
    b.enter(empty);
    let same = b.is_case(values[1], 0)?;
    let result = b.end_scope(same)?;
    b.done(result)?;
    b.enter(left_nonempty);
    let test = b.is_case(values[1], 0)?;
    b.branch(test, unequal, pair);
    b.enter(pair);
    let (lh, lt) = b.uncons(context, values[0])?;
    let (rh, rt) = b.uncons(context, values[1])?;
    let same = child(context, bindings, b, children[0], lh, rh)?;
    b.branch(same, next, unequal);
    b.enter(next);
    let state = b.state(context, &[lt, rt])?;
    let state = b.renew(state)?;
    b.jump(loop_block, vec![state]);
    b.enter(unequal);
    let value = b.boolean(false)?;
    let result = b.end_scope(value)?;
    b.done(result)
}
