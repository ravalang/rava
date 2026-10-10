//! Suite state remains in the sequence; loop and non-loop scratch are separate.
use super::*;

pub(super) fn statements(
    c: &Context<'_, '_, '_>,
    body: &[Statement],
    s: State,
) -> Result<Flow, Diagnostic> {
    let mut flow = vec![(Exit::Local, s)];
    let mut locals = BTreeSet::new();
    let mut span = None;
    for statement in body {
        c.step(3, span.unwrap_or_else(|| body_span(statement)))?;
        let mut out = vec![];
        for (exit, s) in flow {
            if exit != Exit::Local {
                out.push((exit, s));
                continue;
            }
            if let Statement::ForEach {
                item,
                input,
                body,
                target,
                span: sp,
                ..
            } = statement
            {
                span = Some(*sp);
                for_each_statement(c, item, input, body, target, sp, s, &mut out)?;
            } else {
                non_loop_statement(c, statement, s, &mut locals, &mut span, &mut out)?;
            }
        }
        flow = if let Some(sp) = span {
            compact(c, out, sp)?
        } else {
            out
        };
    }
    if let Some(span) = span {
        check_scope(c, &flow, &locals, span)?;
    }
    Ok(flow)
}

#[inline(never)]
fn non_loop_statement(
    c: &Context<'_, '_, '_>,
    statement: &Statement,
    s: State,
    locals: &mut BTreeSet<usize>,
    span: &mut Option<Span>,
    out: &mut Flow,
) -> Result<(), Diagnostic> {
    match statement {
        Statement::Let(b, v) => {
            *span = Some(b.span);
            locals.insert(b.id);
            for (x, mut s) in expr(c, v, s, false)? {
                if x == Exit::Local {
                    introduce(c, &mut s, b)?;
                }
                out.push((x, s));
            }
        }
        Statement::Return(v) | Statement::Yield(v, _) => {
            *span = Some(v.span);
            let dest = if let Statement::Yield(_, id) = statement {
                Exit::Yield(*id)
            } else {
                Exit::Return
            };
            out.extend(expr(c, v, s, false)?.into_iter().map(|(x, mut s)| {
                if x == Exit::Local {
                    s.exit = Some((
                        v.span,
                        if dest == Exit::Return {
                            "return"
                        } else {
                            "yield"
                        },
                    ));
                }
                (if x == Exit::Local { dest } else { x }, s)
            }));
        }
        Statement::Perform(v) => {
            *span = Some(v.span);
            if has_affine(c, &v.ty, v.span)? {
                return Err(c.type_diagnostic(
                    explain::operation(
                        c,
                        Reason::OwnershipDiscard,
                        &v.ty,
                        "perform an operation",
                        "This operation returns a stream owner that is discarded.",
                        "Bind the returned value, then close or transfer its stream.",
                        v.span,
                    ),
                    &v.ty,
                    v.span,
                ));
            }
            out.extend(expr(c, v, s, false)?);
        }
        Statement::Exit {
            kind,
            target,
            value,
            span: sp,
        } => {
            *span = Some(*sp);
            let dest = match kind {
                ast::LoopExit::Next => Exit::Next(*target),
                ast::LoopExit::Finish => Exit::Finish(*target),
                ast::LoopExit::Skip => Exit::Skip(*target),
                ast::LoopExit::Stop => Exit::Stop(*target),
            };
            let paths = if let Some(v) = value {
                expr(c, v, s, false)?
            } else {
                vec![(Exit::Local, s)]
            };
            out.extend(paths.into_iter().map(|(x, mut s)| {
                if x == Exit::Local {
                    s.exit = Some((*sp, "loop exit"));
                }
                (if x == Exit::Local { dest } else { x }, s)
            }));
        }
        Statement::ForEach { .. } => unreachable!("loop dispatched separately"),
    }
    Ok(())
}

#[inline(never)]
// Borrow the original loop inputs and sequence output without a new owner or collection.
#[allow(clippy::too_many_arguments)]
fn for_each_statement(
    c: &Context<'_, '_, '_>,
    item: &Binding,
    input: &Expr,
    body: &[Statement],
    target: &usize,
    sp: &Span,
    s: State,
    out: &mut Flow,
) -> Result<(), Diagnostic> {
    for (x, mut s) in expr(c, input, s, false)? {
        if x != Exit::Local {
            out.push((x, s));
            continue;
        }
        let original = prepare_iteration(c, item, &mut s)?;
        let paths = statements(c, body, s)?;
        complete_iteration(c, item, input, target, sp, original, paths, out)?;
    }
    Ok(())
}

#[inline(never)]
fn prepare_iteration(
    c: &Context<'_, '_, '_>,
    item: &Binding,
    s: &mut State,
) -> Result<State, Diagnostic> {
    let original = s.copy(c, item.span)?;
    introduce(c, s, item)?;
    Ok(original)
}

#[inline(never)]
// Move existing loop owners beside borrowed inputs and the sequence's output Vec.
#[allow(clippy::too_many_arguments)]
fn complete_iteration(
    c: &Context<'_, '_, '_>,
    item: &Binding,
    input: &Expr,
    target: &usize,
    sp: &Span,
    original: State,
    paths: Flow,
    out: &mut Flow,
) -> Result<(), Diagnostic> {
    check_scope(c, &paths, &BTreeSet::from([item.id]), *sp)?;
    out.push((Exit::Local, original.copy(c, *sp)?));
    for (x, mut s) in paths {
        if matches!(x, Exit::Local) || x == Exit::Skip(*target) {
            if !s.same_live(c, &original, *sp)? {
                original.compare_work(
                    c,
                    2 * crate::package::interface::admission::btree_comparisons(
                        original.live.len(),
                    ),
                    *sp,
                )?;
                let binding = original
                    .owners
                    .get(
                        original
                            .live
                            .keys()
                            .find(|id| s.live.get(id) != original.live.get(id))
                            .expect("changed outer owner"),
                    )
                    .expect("outer binding");
                return Err(c.binding_diagnostic(
                    explain::iteration(
                        c.presentation_context(),
                        binding,
                        "for each",
                        &super::resource_noun(c, &binding.ty, *sp),
                        *sp,
                    ),
                    binding,
                ));
            }
        } else {
            if has_affine(c, &item.ty, item.span)? {
                return Err(c.type_diagnostic(
                    explain::remainder(c, &input.ty, &super::resource_noun(c, &input.ty, *sp), *sp),
                    &input.ty,
                    *sp,
                ));
            }
            out.push((
                if x == Exit::Stop(*target) {
                    s.exit = None;
                    Exit::Local
                } else {
                    x
                },
                s,
            ));
        }
    }
    Ok(())
}
