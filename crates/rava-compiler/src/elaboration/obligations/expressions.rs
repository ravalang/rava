//! Variant scratch stays separate from recursive obligation dispatch.
use super::*;

pub(super) fn expression(
    checker: &Checker<'_>,
    expr: &Expr,
    mut pending: Pending,
) -> Result<Flow, Diagnostic> {
    match &expr.kind {
        Kind::Binding(binding) => {
            pending.remove(&binding.id);
            Ok(start(pending))
        }
        Kind::Missing(_) | Kind::Literal(_) => Ok(start(pending)),
        Kind::Construct { payload, .. } => {
            if let Some(payload) = payload {
                expression(checker, payload, pending)
            } else {
                Ok(start(pending))
            }
        }
        Kind::Record(fields) => expressions(checker, fields.iter().map(|(_, e)| e), pending),
        Kind::List(values) => expressions(checker, values, pending),
        Kind::Pair(a, b) => expressions(checker, [a.as_ref(), b.as_ref()], pending),
        Kind::Unary(_, value) | Kind::Project(value, ..) | Kind::Coerce(value) => {
            expression(checker, value, pending)
        }
        Kind::Binary(op, a, b) => binary(checker, op, a, b, pending),
        Kind::Call { target, arguments } => call(checker, target, arguments, pending),
        Kind::Function { target, captures } => function(checker, target, captures, pending),
        Kind::Conditional(condition, yes, no) => conditional(checker, condition, yes, no, pending),
        Kind::Match {
            subject,
            arms,
            target,
        } => matched(checker, subject, arms, target, pending),
        Kind::Pipeline {
            initial,
            stages,
            subject,
            result,
        } => pipeline(checker, initial, stages, subject, result, pending),
        Kind::Repeat {
            state,
            initial,
            body,
            target,
        } => repeat(checker, state, initial, body, target, pending),
        Kind::Propagate(value, _) => propagate(checker, expr, value, pending),
        Kind::Extract(value, index) => extract(checker, value, index, pending),
    }
}

#[inline(never)]
fn binary(
    checker: &Checker<'_>,
    op: &ast::Binary,
    a: &Expr,
    b: &Expr,
    pending: Pending,
) -> Result<Flow, Diagnostic> {
    let first = expression(checker, a, pending)?;
    if matches!(op, ast::Binary::And | ast::Binary::Or) {
        let mut result = first.clone();
        merge_flows(&mut result, continuation(checker, first, b)?);
        Ok(result)
    } else {
        continuation(checker, first, b)
    }
}

#[inline(never)]
fn call(
    checker: &Checker<'_>,
    target: &Target,
    arguments: &[(String, Expr)],
    pending: Pending,
) -> Result<Flow, Diagnostic> {
    let mut flow = target_value(checker, target, pending)?;
    for (_, value) in arguments {
        flow = continuation(checker, flow, value)?;
    }
    Ok(flow)
}

#[inline(never)]
fn function(
    checker: &Checker<'_>,
    target: &Target,
    captures: &[Binding],
    mut pending: Pending,
) -> Result<Flow, Diagnostic> {
    for binding in captures {
        pending.remove(&binding.id);
    }
    target_value(checker, target, pending)
}

#[inline(never)]
fn conditional(
    checker: &Checker<'_>,
    condition: &Expr,
    yes: &Expr,
    no: &Expr,
    pending: Pending,
) -> Result<Flow, Diagnostic> {
    let initial = expression(checker, condition, pending)?;
    let mut result = Flow::new();
    for (exit, state) in initial {
        if exit == Exit::Local {
            merge_flows(&mut result, expression(checker, yes, state.clone())?);
            merge_flows(&mut result, expression(checker, no, state)?);
        } else {
            merge(&mut result, exit, state);
        }
    }
    Ok(result)
}

#[inline(never)]
fn matched(
    checker: &Checker<'_>,
    subject: &Expr,
    arms: &[Arm],
    target: &usize,
    pending: Pending,
) -> Result<Flow, Diagnostic> {
    let initial = expression(checker, subject, pending)?;
    let mut result = Flow::new();
    for (exit, state) in initial {
        if exit != Exit::Local {
            merge(&mut result, exit, state);
            continue;
        }
        let shared = Rc::new(state);
        let mut available: Alternatives = match_classes(checker, subject, arms)?
            .into_iter()
            .map(|key| (key, Rc::clone(&shared)))
            .collect();
        for arm in arms {
            let key = pattern_key(&arm.pattern)?;
            let selected_keys: Vec<_> = available
                .keys()
                .filter(|candidate| key.as_ref().is_none_or(|key| key == *candidate))
                .cloned()
                .collect();
            if selected_keys.is_empty() {
                continue;
            }
            let selected_paths: Vec<_> = selected_keys
                .iter()
                .map(|key| (key.clone(), Rc::clone(&available[key])))
                .collect();
            let bindings = pattern_bindings(&arm.pattern);
            let owned = bindings.iter().map(|b| b.id).collect::<BTreeSet<_>>();
            let mut selected = selected_pending(&available, &selected_keys);
            for binding in &bindings {
                introduce(checker, &mut selected, binding);
            }
            // Matched paths continue through the guard/body. Only a false
            // guard makes them available to subsequent arms again.
            for key in &selected_keys {
                available.remove(key);
            }
            let guarded = if let Some(guard) = &arm.guard {
                expression(checker, guard, selected)?
            } else {
                start(selected)
            };
            for (guard_exit, selected) in guarded {
                if guard_exit != Exit::Local {
                    merge(&mut result, guard_exit, selected);
                    continue;
                }
                if arm.guard.is_some() || arm.pattern.nested_refutable() {
                    let mut rejected = selected.clone();
                    for binding in &bindings {
                        rejected.remove(&binding.id);
                    }
                    // Earlier guards may already have consumed a result
                    // on just one class. Keep that fact when a wildcard
                    // guard joins classes for its single body analysis.
                    let mut by_input = BTreeMap::new();
                    for (key, incoming) in &selected_paths {
                        let state = by_input.entry(Rc::as_ptr(incoming)).or_insert_with(|| {
                            let mut state = (**incoming).clone();
                            state.retain(|id, _| rejected.contains_key(id));
                            Rc::new(state)
                        });
                        available.insert(key.clone(), Rc::clone(state));
                    }
                }
                let flow = statements(checker, &arm.body, selected, &owned)?;
                for (exit, state) in flow {
                    merge(
                        &mut result,
                        if exit == Exit::Yield(*target) {
                            Exit::Local
                        } else {
                            exit
                        },
                        state,
                    );
                }
            }
        }
    }
    Ok(result)
}

#[inline(never)]
fn pipeline(
    checker: &Checker<'_>,
    initial: &Expr,
    stages: &[(Binding, Expr)],
    subject: &Binding,
    result: &Expr,
    pending: Pending,
) -> Result<Flow, Diagnostic> {
    let mut flow = expression(checker, initial, pending)?;
    for (binding, value) in stages {
        if let Some(state) = flow.get_mut(&Exit::Local) {
            introduce(checker, state, binding);
        }
        flow = continuation(checker, flow, value)?;
        check_owned(checker, &flow, &BTreeSet::from([binding.id]))?;
    }
    if let Some(state) = flow.get_mut(&Exit::Local) {
        introduce(checker, state, subject);
    }
    flow = continuation(checker, flow, result)?;
    check_owned(checker, &flow, &BTreeSet::from([subject.id]))?;
    Ok(flow)
}

#[inline(never)]
fn repeat(
    checker: &Checker<'_>,
    state: &Binding,
    initial: &Expr,
    body: &[Statement],
    target: &usize,
    pending: Pending,
) -> Result<Flow, Diagnostic> {
    let initial = expression(checker, initial, pending)?;
    let mut output = Flow::new();
    for (exit, mut values) in initial {
        if exit != Exit::Local {
            merge(&mut output, exit, values);
            continue;
        }
        introduce(checker, &mut values, state);
        let flow = statements(checker, body, values, &BTreeSet::from([state.id]))?;
        for (exit, values) in flow {
            match exit {
                Exit::Next(id) if id == *target => {}
                Exit::Finish(id) if id == *target => merge(&mut output, Exit::Local, values),
                _ => merge(&mut output, exit, values),
            }
        }
    }
    Ok(output)
}

#[inline(never)]
fn propagate(
    checker: &Checker<'_>,
    expr: &Expr,
    value: &Expr,
    pending: Pending,
) -> Result<Flow, Diagnostic> {
    let mut flow = expression(checker, value, pending)?;
    if let Some(state) = flow.get(&Exit::Local).cloned() {
        merge(&mut flow, Exit::Return, leaving(state, expr.span));
    }
    Ok(flow)
}

#[inline(never)]
fn extract(
    checker: &Checker<'_>,
    value: &Expr,
    index: &Option<Box<Expr>>,
    pending: Pending,
) -> Result<Flow, Diagnostic> {
    if let Some(index) = index {
        let flow = expression(checker, index, pending)?;
        continuation(checker, flow, value)
    } else {
        expression(checker, value, pending)
    }
}
