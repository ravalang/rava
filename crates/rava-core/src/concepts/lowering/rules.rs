use super::*;
use rava_source::identity::{InlineType, SymbolKind};

pub(super) struct Identity<'a> {
    pub rule: &'a SymbolKey,
    pub fingerprint: &'a str,
    pub label: &'a str,
    pub case: usize,
    pub must: bool,
}
pub(super) fn check(
    context: &Context<'_>,
    recipe: &LoweringRecipe,
    prototype: &Function,
    identity: Identity<'_>,
) -> Result<Function, VerificationError> {
    let Identity {
        rule,
        fingerprint,
        label,
        case,
        must,
    } = identity;
    // The targets are the rule, its explanation and evidence when it has them, and the closure
    // dispatcher.
    let (explanation, evidence, dispatcher) = match recipe.targets.len() {
        2 => (None, None, recipe.targets[1]),
        4 => (
            Some(recipe.targets[1]),
            Some(recipe.targets[2]),
            recipe.targets[3],
        ),
        _ => return Err(bad()),
    };
    if prototype.parameters.len() != 2
        || prototype.effects != 0
        || case == 0
        || label.is_empty()
        || label.len() > 16_384
        || label.chars().any(char::is_control)
    {
        return Err(bad());
    }
    let subject = prototype.parameters[0].ty;
    let closure = prototype.parameters[1].ty;
    let target = context.function(recipe.targets[0])?;
    let FunctionOrigin::Source(origin) = context.origin(recipe.targets[0])? else {
        return Err(bad());
    };
    if origin.declaration != *rule
        || rule.kind != SymbolKind::Rule
        || origin.derivation != crate::source_ownership::SourceDerivation::Body
        || !origin.type_arguments.is_empty()
        || target.effects != 0
        || target.result_type != Type::Bool
        || !context.rules.iter().any(|r| {
            r.key == *rule && r.fingerprint == fingerprint && r.subject == subject.native_kind()
        })
        || !context.role(closure, TypeRole::Function)
    {
        return Err(bad());
    }
    if let Some(explanation) = explanation {
        let explaining = context.function(explanation)?;
        let FunctionOrigin::Source(explained) = context.origin(explanation)? else {
            return Err(bad());
        };
        if explained.declaration != *rule
            || !matches!(
                explained.derivation,
                crate::source_ownership::SourceDerivation::SourceLowering { .. }
            )
            || explaining.effects != 0
            || explaining.result_type != Type::String
            || explaining.parameters.len() != 1
            || explaining.parameters[0].ty != subject
        {
            return Err(bad());
        }
    }
    if let Some(evidence) = evidence {
        let giving = context.function(evidence)?;
        let FunctionOrigin::Source(given) = context.origin(evidence)? else {
            return Err(bad());
        };
        if given.declaration != *rule
            || !matches!(
                given.derivation,
                crate::source_ownership::SourceDerivation::SourceLowering { .. }
            )
            || giving.effects != 0
            || !context.role(giving.result_type, TypeRole::RuleEvidence)
            || giving.parameters.len() != 1
            || giving.parameters[0].ty != subject
        {
            return Err(bad());
        }
    }
    let dispatch = context.lowering(dispatcher)?;
    if dispatch.kind != LoweringKind::ClosureDispatch
        || dispatch.targets.get(case - 1) != Some(&recipe.targets[0])
        || context
            .function(dispatcher)?
            .parameters
            .first()
            .is_none_or(|p| p.ty != closure)
    {
        return Err(bad());
    }
    let payload = context.cases(closure)?.get(case).ok_or_else(bad)?.payload;
    let fields = payload
        .map(|env| context.fields(env))
        .transpose()?
        .unwrap_or(&[]);
    if target
        .parameters
        .iter()
        .map(|p| p.ty)
        .ne(fields.iter().map(|f| f.ty).chain([subject]))
    {
        return Err(bad());
    }
    let output = prototype.result_type;
    if must {
        if !context.role(output, TypeRole::Outcome) {
            return Err(bad());
        }
        let evidence = context.payload(output, 0)?;
        let meta = context.meta(evidence)?;
        if !matches!(&meta.form, Some(InlineType::Validated { rule: actual, fingerprint: fp, .. }) if actual == rule && fp == fingerprint)
            || context.field(evidence, 0)? != subject
            || !context.role(context.payload(output, 1)?, TypeRole::RuleViolation)
            || context.field(context.payload(output, 1)?, 0)? != subject
        {
            return Err(bad());
        }
    } else if !context.role(output, TypeRole::Assessment) || context.field(output, 0)? != subject {
        return Err(bad());
    }
    let mut b = Builder::new(prototype);
    let value = b.args[0];
    let callback = b.args[1];
    let matches = b.is_case(closure, callback, case)?;
    let checked = b.block();
    let wrong = b.block();
    b.branch(matches, checked, wrong);
    b.current = checked.0;
    let mut args = vec![];
    if let Some(env) = payload {
        let captures = b.payload(context, closure, callback, case)?;
        for index in 0..fields.len() {
            args.push(b.project(context, env, captures, index)?);
        }
    }
    args.push(value);
    let passes = b.emit(
        Type::Bool,
        Operation::Call {
            function: recipe.targets[0],
            arguments: args,
        },
    );
    let yes = b.block();
    let no = b.block();
    b.branch(passes, yes, no);
    b.current = yes.0;
    if must {
        let checked = b.record(context.payload(output, 0)?, vec![value])?;
        let result = b.construct(output, 0, Some(checked))?;
        b.ret(result);
    } else {
        let list = context.field(output, 1)?;
        let empty = b.construct(list, 0, None)?;
        let assessment = b.record(output, vec![value, empty])?;
        b.ret(assessment);
    }
    b.current = no.0;
    let name = b.text(label);
    let fingerprint = b.text(fingerprint);
    let explanation = match explanation {
        Some(function) => b.emit(
            Type::String,
            Operation::Call {
                function,
                arguments: vec![value],
            },
        ),
        None => b.text(format!("Required rule: {label}")),
    };
    let text = context.builtin("Text")?;
    let explanation = b.emit(
        text,
        Operation::Collection {
            operation: CollectionOp::MakePlainText,
            arguments: vec![explanation],
        },
    );
    let evidence = match evidence {
        Some(function) => {
            let found = context.function(function)?.result_type;
            Some(b.emit(
                found,
                Operation::Call {
                    function,
                    arguments: vec![value],
                },
            ))
        }
        None => None,
    };
    if must {
        let mut fields = vec![value, name, fingerprint, explanation];
        fields.extend(evidence);
        let issue = b.record(context.payload(output, 1)?, fields)?;
        let result = b.construct(output, 1, Some(issue))?;
        b.ret(result);
    } else {
        let list = context.field(output, 1)?;
        let link = context.payload(list, 1)?;
        let concern = context.field(link, 0)?;
        if !context.role(concern, TypeRole::Concern) {
            return Err(bad());
        }
        let mut fields = vec![name, fingerprint, explanation];
        fields.extend(evidence);
        let concern = b.record(concern, fields)?;
        let empty = b.construct(list, 0, None)?;
        let link = b.record(link, vec![concern, empty])?;
        let list = b.construct(list, 1, Some(link))?;
        let assessment = b.record(output, vec![value, list])?;
        b.ret(assessment);
    }
    Ok(b.function)
}
