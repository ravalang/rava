use super::*;

fn closure<'a>(
    context: &'a Context<'_>,
    ty: Type,
) -> Result<&'a [crate::VariantCase], VerificationError> {
    if !context.role(ty, TypeRole::Function) {
        return Err(bad());
    }
    let cases = context.cases(ty)?;
    if cases
        .first()
        .is_none_or(|c| c.name != "Invalid" || c.payload.is_some())
    {
        return Err(bad());
    }
    Ok(cases)
}
pub(super) fn construct(
    context: &Context<'_>,
    recipe: &LoweringRecipe,
    prototype: &Function,
    case: usize,
) -> Result<Function, VerificationError> {
    if prototype.effects != 0 || recipe.targets.len() != 1 || case == 0 {
        return Err(bad());
    }
    let ty = prototype.result_type;
    let selected = closure(context, ty)?.get(case).ok_or_else(bad)?;
    let dispatcher = context.function(recipe.targets[0])?;
    let dispatch_recipe = context.lowering(recipe.targets[0])?;
    if dispatch_recipe.kind != LoweringKind::ClosureDispatch
        || dispatcher.parameters.first().is_none_or(|p| p.ty != ty)
        || dispatch_recipe.targets.len() + 1 != context.cases(ty)?.len()
    {
        return Err(bad());
    }
    let fields = selected
        .payload
        .map(|env| context.fields(env))
        .transpose()?
        .unwrap_or(&[]);
    if fields
        .iter()
        .map(|f| f.ty)
        .ne(prototype.parameters.iter().map(|p| p.ty))
        || fields
            .iter()
            .enumerate()
            .any(|(i, f)| f.name != format!("capture{i}"))
    {
        return Err(bad());
    }
    // The exact corresponding dispatch target must accept these captures first.
    let target = context.function(*dispatch_recipe.targets.get(case - 1).ok_or_else(bad)?)?;
    if target.parameters.iter().map(|p| p.ty).ne(fields
        .iter()
        .map(|f| f.ty)
        .chain(dispatcher.parameters.iter().skip(1).map(|p| p.ty)))
        || target.result_type != dispatcher.result_type
        || target.effects & !dispatcher.effects != 0
    {
        return Err(bad());
    }
    let mut b = Builder::new(prototype);
    let payload = selected
        .payload
        .map(|env| b.record(env, b.args.clone()))
        .transpose()?;
    let value = b.construct(ty, case, payload)?;
    b.ret(value);
    Ok(b.function)
}
pub(super) fn dispatch(
    context: &Context<'_>,
    recipe: &LoweringRecipe,
    prototype: &Function,
) -> Result<Function, VerificationError> {
    let ty = prototype.parameters.first().ok_or_else(bad)?.ty;
    let cases = closure(context, ty)?;
    let (parameters, result, effects) = context.signature(ty)?;
    if recipe.targets.len() + 1 != cases.len()
        || parameters
            .iter()
            .copied()
            .ne(prototype.parameters.iter().skip(1).map(|p| p.ty))
        || result != prototype.result_type
        || effects != prototype.effects
    {
        return Err(bad());
    }
    let mut b = Builder::new(prototype);
    let value = b.args[0];
    for (index, case) in cases.iter().enumerate().skip(1) {
        let target_id = recipe.targets[index - 1];
        let target = context.function(target_id)?;
        let fields = case
            .payload
            .map(|env| context.fields(env))
            .transpose()?
            .unwrap_or(&[]);
        if fields
            .iter()
            .enumerate()
            .any(|(i, f)| f.name != format!("capture{i}"))
            || target.parameters.iter().map(|p| p.ty).ne(fields
                .iter()
                .map(|f| f.ty)
                .chain(prototype.parameters.iter().skip(1).map(|p| p.ty)))
            || target.result_type != prototype.result_type
            || target.effects & !prototype.effects != 0
        {
            return Err(bad());
        }
        let matches = b.is_case(ty, value, index)?;
        let yes = b.block();
        let no = b.block();
        b.branch(matches, yes, no);
        b.current = yes.0;
        let mut arguments = vec![];
        if let Some(env) = case.payload {
            let payload = b.payload(context, ty, value, index)?;
            for field in 0..fields.len() {
                arguments.push(b.project(context, env, payload, field)?);
            }
        }
        arguments.extend(b.args.iter().skip(1).copied());
        b.function.blocks[b.current].terminator = Terminator::TailCall {
            function: target_id,
            arguments,
        };
        b.current = no.0;
    }
    // Invalid and unregistered cases follow the existing internal fault path.
    Ok(b.function)
}
