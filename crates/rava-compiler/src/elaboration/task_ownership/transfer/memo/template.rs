//! Complete declaration summaries substitute their exact ordinal leaves.
use super::*;
use crate::elaboration::task_ownership::storage::{
    building::{BuiltValue, ValueBuilder},
    shared::Session,
};
use std::{collections::btree_map, slice};

type Frame<'input, 'build, 'a, 'm> = (
    TaskFunction<'a, 'm>,
    [&'input Value<'a, 'm>; 2],
    &'input GenericFacts<'a, 'm>,
    &'input Signature,
    FormalGeneric<'a, 'm>,
    Option<&'input FormalKey>,
    std::collections::btree_set::Iter<'input, FormalKey>,
    btree_map::Iter<'input, String, Value<'a, 'm>>,
    slice::Iter<'input, Value<'a, 'm>>,
    &'input str,
    [&'input mut ValueBuilder<'build, 'a, 'm>; 2],
    BuiltValue<'build, 'a, 'm>,
    Option<BuiltValue<'build, 'a, 'm>>,
    [usize; 5],
    [bool; 3],
    Result<BuiltValue<'build, 'a, 'm>, Diagnostic>,
    Result<(), Diagnostic>,
);
fn workspace() -> usize {
    (MAX_TYPE_DEPTH + 1) * size_of::<Frame<'_, '_, '_, '_>>()
        + size_of::<AdmittedTask<Value<'_, '_>>>()
        + size_of::<Span>()
        + size_of::<Session<'_>>()
}

pub(super) fn instantiate<'a, 'm>(
    function: TaskFunction<'a, 'm>,
    template: &Value<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    retained: usize,
    at: Span,
    session: &mut Session<'_>,
) -> Result<AdmittedTask<Value<'a, 'm>>, Diagnostic> {
    session.build_value(retained.saturating_add(workspace()), at, |builder| {
        builder.charge(6)?;
        let signature = &function.body().signature;
        if incoming.len() != signature.rigids.len()
            || signature.generic_names.len() != signature.rigids.len()
        {
            return Err(builder.reference(
                "A template substitution needs every actual generic ordinal exactly once.",
            ));
        }
        let value = node(function, template, incoming, 0, builder)?;
        builder.complete_value(value)
    })
}

#[inline(never)]
fn node<'build, 'a, 'm>(
    function: TaskFunction<'a, 'm>,
    template: &Value<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    depth: usize,
    builder: &mut ValueBuilder<'build, 'a, 'm>,
) -> Result<BuiltValue<'build, 'a, 'm>, Diagnostic> {
    builder.charge(15)?;
    if depth > MAX_TYPE_DEPTH {
        return Err(type_diagnostics::limit(
            "task capture type levels",
            MAX_TYPE_DEPTH,
            depth,
            "R058",
            function.body().span,
        ));
    }
    if !template.cells.is_empty() || !template.closures.is_empty() {
        return Err(builder.reference(
            "A declaration query template contains static paths and exact ordinal leaves.",
        ));
    }
    if !template.formals.empty() {
        builder.charge(16)?;
        if template.local
            || !template.fields.is_empty()
            || !template.items.is_empty()
            || template.formals.encounter.len() != 1
            || template.formals.membership.len() != 1
        {
            return Err(builder
                .reference("An ordinal template leaf contains exactly one declaration atom."));
        }
        let atom = template.formals.encounter[0];
        let signature = &function.body().signature;
        if atom.function != function
            || signature.rigids.get(atom.ordinal) != Some(&atom.rigid)
            || template.formals.membership.iter().next() != Some(&atom.key())
        {
            return Err(builder
                .reference("A template ordinal retains its exact checked function and rigid."));
        }
        builder.charge(2)?;
        let value = incoming.get(atom.ordinal).ok_or_else(|| {
            builder.reference("A template ordinal needs its corresponding complete actual facts.")
        })?;
        return builder.copy(value, depth);
    }
    let mut parent = if template.local {
        builder.local(depth)?
    } else {
        builder.empty(depth)?
    };
    let mut fields = template.fields.iter();
    loop {
        builder.charge(3)?;
        let Some((name, value)) = fields.next() else {
            break;
        };
        child_depth(depth, function.body().span, builder)?;
        let mut child = Some(node(function, value, incoming, depth + 1, builder)?);
        if !builder.dispose_if_empty(&mut child)? {
            builder.field(&mut parent, name, &mut child)?;
        }
    }
    let mut items = template.items.iter();
    loop {
        builder.charge(3)?;
        let Some(value) = items.next() else {
            break;
        };
        child_depth(depth, function.body().span, builder)?;
        let mut child = Some(node(function, value, incoming, depth + 1, builder)?);
        if !builder.dispose_if_empty(&mut child)? {
            builder.item(&mut parent, &mut child)?;
        }
    }
    Ok(parent)
}

fn child_depth(
    depth: usize,
    at: Span,
    builder: &mut ValueBuilder<'_, '_, '_>,
) -> Result<(), Diagnostic> {
    builder.charge(2)?;
    if depth >= MAX_TYPE_DEPTH {
        return Err(type_diagnostics::limit(
            "task capture type levels",
            MAX_TYPE_DEPTH,
            depth + 1,
            "R058",
            at,
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
