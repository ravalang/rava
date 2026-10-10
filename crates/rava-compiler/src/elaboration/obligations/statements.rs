//! The suite frame keeps sequence state; loop execution owns its own scratch.
use super::*;

pub(super) fn statements(
    checker: &Checker<'_>,
    body: &[Statement],
    pending: Pending,
    initial_owned: &BTreeSet<usize>,
) -> Result<Flow, Diagnostic> {
    let mut flow = start(pending);
    let mut owned = initial_owned.clone();
    for statement in body {
        let Some(pending) = flow.remove(&Exit::Local) else {
            break;
        };
        let next = if let Statement::ForEach {
            item,
            index,
            input,
            body,
            target,
            ..
        } = statement
        {
            for_each_statement(checker, item, index, input, body, target, pending)?
        } else {
            non_loop_statement(checker, statement, pending, &mut owned)?
        };
        merge_flows(&mut flow, next);
    }
    check_owned(checker, &flow, &owned)?;
    Ok(flow)
}

#[inline(never)]
fn non_loop_statement(
    checker: &Checker<'_>,
    statement: &Statement,
    pending: Pending,
    owned: &mut BTreeSet<usize>,
) -> Result<Flow, Diagnostic> {
    let next = match statement {
        Statement::Let(binding, value) => {
            let mut next = expression(checker, value, pending)?;
            if let Some(values) = next.get_mut(&Exit::Local) {
                introduce(checker, values, binding);
            }
            owned.insert(binding.id);
            next
        }
        Statement::Return(value) | Statement::Yield(value, _) => {
            let exit = match statement {
                Statement::Return(_) => Exit::Return,
                Statement::Yield(_, id) => Exit::Yield(*id),
                _ => unreachable!(),
            };
            let mut next = expression(checker, value, pending)?;
            if let Some(values) = next.remove(&Exit::Local) {
                merge(&mut next, exit, leaving(values, value.span));
            }
            next
        }
        Statement::Perform(value) => expression(checker, value, pending)?,
        Statement::Exit {
            kind,
            target,
            value,
            span,
        } => {
            let exit = match kind {
                ast::LoopExit::Next => Exit::Next(*target),
                ast::LoopExit::Finish => Exit::Finish(*target),
                ast::LoopExit::Skip => Exit::Skip(*target),
                ast::LoopExit::Stop => Exit::Stop(*target),
            };
            let mut next = if let Some(value) = value {
                expression(checker, value, pending)?
            } else {
                start(pending)
            };
            if let Some(values) = next.remove(&Exit::Local) {
                merge(&mut next, exit, leaving(values, *span));
            }
            next
        }
        Statement::ForEach { .. } => unreachable!("loop dispatched separately"),
    };
    Ok(next)
}

#[inline(never)]
fn for_each_statement(
    checker: &Checker<'_>,
    item: &Binding,
    index: &Option<(Binding, bool)>,
    input: &Expr,
    body: &[Statement],
    target: &usize,
    mut pending: Pending,
) -> Result<Flow, Diagnostic> {
    let input_flow = expression(checker, input, std::mem::take(&mut pending))?;
    let mut next = Flow::new();
    for (exit, values) in input_flow {
        if exit != Exit::Local {
            merge(&mut next, exit, values);
            continue;
        }
        merge(&mut next, Exit::Local, values.clone());
        let mut current = values;
        introduce(checker, &mut current, item);
        let mut scope = BTreeSet::from([item.id]);
        if let Some((index, _)) = index {
            scope.insert(index.id);
        }
        for (exit, values) in statements(checker, body, current, &scope)? {
            let exit = match exit {
                Exit::Skip(id) | Exit::Stop(id) if id == *target => Exit::Local,
                _ => exit,
            };
            merge(&mut next, exit, values);
        }
    }
    Ok(next)
}
