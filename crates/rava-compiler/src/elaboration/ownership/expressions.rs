//! Variant-specific ownership workspace stays outside the recursive dispatcher.
use super::*;

// Preparation moves existing state/evidence headers; keeping them inline adds no allocation.
#[allow(clippy::large_enum_variant)]
enum PreparedExpression {
    Projection(Flow),
    Ready {
        state: State,
        operation: Option<(Span, String, OwnershipAction)>,
        conditions: Vec<Condition>,
    },
}

pub(super) fn expr(
    c: &Context<'_, '_, '_>,
    e: &Expr,
    s: State,
    borrow: bool,
) -> Result<Flow, Diagnostic> {
    c.step(3, e.span)?;
    let (s, enclosing_operation, enclosing_conditions) = match prepare_expression(c, e, s, borrow)?
    {
        PreparedExpression::Projection(flow) => return Ok(flow),
        PreparedExpression::Ready {
            state,
            operation,
            conditions,
        } => (state, operation, conditions),
    };
    let execute = execution(e);
    let out = execute(c, e, s, borrow)?;
    complete_expression(c, out, enclosing_operation, enclosing_conditions, e.span)
}

type Execute = fn(&Context<'_, '_, '_>, &Expr, State, bool) -> Result<Flow, Diagnostic>;

#[inline(never)]
fn execution(e: &Expr) -> Execute {
    match &e.kind {
        Kind::Missing(_) | Kind::Literal(_) => literal,
        Kind::Binding(_) => binding,
        Kind::Construct { .. } => construct,
        Kind::Record(_) => record,
        Kind::List(_) => list,
        Kind::Pair(..) => pair,
        Kind::Unary(..) | Kind::Coerce(_) => unary,
        Kind::Project(..) => project,
        Kind::Binary(..) => binary,
        Kind::Call { .. } => call,
        Kind::Function { .. } => function,
        Kind::Conditional(..) => conditional,
        Kind::Match { .. } => matched,
        Kind::Pipeline { .. } => pipeline,
        Kind::Repeat { .. } => repeat,
        Kind::Propagate(..) => propagate,
        Kind::Extract(..) => extract,
    }
}

#[inline(never)]
fn literal(
    _c: &Context<'_, '_, '_>,
    _e: &Expr,
    s: State,
    _borrow: bool,
) -> Result<Flow, Diagnostic> {
    Ok(vec![(Exit::Local, s)])
}

#[inline(never)]
fn binding(
    _c: &Context<'_, '_, '_>,
    _e: &Expr,
    _s: State,
    _borrow: bool,
) -> Result<Flow, Diagnostic> {
    unreachable!()
}

#[inline(never)]
fn construct(
    c: &Context<'_, '_, '_>,
    e: &Expr,
    s: State,
    _borrow: bool,
) -> Result<Flow, Diagnostic> {
    let Kind::Construct { payload, .. } = &e.kind else {
        unreachable!("selected construction")
    };
    if let Some(p) = payload {
        expr(c, p, s, false)
    } else {
        Ok(vec![(Exit::Local, s)])
    }
}

#[inline(never)]
fn record(c: &Context<'_, '_, '_>, e: &Expr, s: State, _borrow: bool) -> Result<Flow, Diagnostic> {
    let Kind::Record(f) = &e.kind else {
        unreachable!("selected record")
    };
    values(c, f.iter().map(|(_, e)| e), s)
}

#[inline(never)]
fn list(c: &Context<'_, '_, '_>, e: &Expr, s: State, _borrow: bool) -> Result<Flow, Diagnostic> {
    let Kind::List(v) = &e.kind else {
        unreachable!("selected list")
    };
    values(c, v, s)
}

#[inline(never)]
fn pair(c: &Context<'_, '_, '_>, e: &Expr, s: State, _borrow: bool) -> Result<Flow, Diagnostic> {
    let Kind::Pair(a, b) = &e.kind else {
        unreachable!("selected pair")
    };
    values(c, [a.as_ref(), b.as_ref()], s)
}

#[inline(never)]
fn unary(c: &Context<'_, '_, '_>, e: &Expr, s: State, borrow: bool) -> Result<Flow, Diagnostic> {
    let (Kind::Unary(_, v) | Kind::Coerce(v)) = &e.kind else {
        unreachable!("selected unary expression")
    };
    expr(c, v, s, borrow)
}

#[inline(never)]
fn prepare_expression(
    c: &Context<'_, '_, '_>,
    e: &Expr,
    mut s: State,
    borrow: bool,
) -> Result<PreparedExpression, Diagnostic> {
    s.copy_work(c, e.span)?;
    let enclosing_operation = s.operation.clone();
    let enclosing_conditions = s.conditions.clone();
    if let Some((b, path)) = projection(e) {
        consume(c, &mut s, b, &path, borrow, e.span)?;
        return Ok(PreparedExpression::Projection(vec![(Exit::Local, s)]));
    }
    if borrow
        && has_affine(c, &e.ty, e.span)?
        && matches!(
            e.kind,
            Kind::Call { .. }
                | Kind::List(_)
                | Kind::Pair(..)
                | Kind::Record(_)
                | Kind::Construct { .. }
        )
    {
        return Err(c.type_diagnostic(
            explain::operation(
                c,
                Reason::OwnershipBorrowTemporary,
                &e.ty,
                "borrow a temporary",
                "This borrowed stream has no owner after the operation.",
                "Bind the result first, then borrow it and close or transfer its owner.",
                e.span,
            ),
            &e.ty,
            e.span,
        ));
    }
    Ok(PreparedExpression::Ready {
        state: s,
        operation: enclosing_operation,
        conditions: enclosing_conditions,
    })
}

#[inline(never)]
fn complete_expression(
    c: &Context<'_, '_, '_>,
    out: Flow,
    enclosing_operation: Option<(Span, String, OwnershipAction)>,
    enclosing_conditions: Vec<Condition>,
    span: Span,
) -> Result<Flow, Diagnostic> {
    let mut out = out;
    for (_, state) in &mut out {
        c.step(
            enclosing_operation
                .as_ref()
                .map_or(0, |(_, text, _)| text.len())
                + enclosing_conditions
                    .iter()
                    .map(|condition| condition.description.len())
                    .sum::<usize>()
                + 4,
            span,
        )?;
        state.operation = enclosing_operation.clone();
        state.conditions = enclosing_conditions.clone();
    }
    compact(c, out, span)
}

#[inline(never)]
fn project(c: &Context<'_, '_, '_>, e: &Expr, s: State, borrow: bool) -> Result<Flow, Diagnostic> {
    let Kind::Project(v, field, _) = &e.kind else {
        unreachable!("selected projection")
    };
    let field = field.as_str();
    let out = {
        let remaining = parts(c, &v.ty, v.span, &mut BTreeSet::new(), 0)?;
        if remaining
            .iter()
            .any(|p| p != field && !p.starts_with(&format!("{field}.")))
        {
            return Err(c.type_diagnostic(explain::operation(
                c,
                Reason::OwnershipDiscard,
                &v.ty,
                "project a temporary record",
                format!(
                    "Selecting `{field}` leaves another stream owner in this temporary record."
                ),
                "Bind the record first so its remaining stream fields can be closed or transferred.",
                e.span,
            ), &v.ty, e.span));
        }
        expr(c, v, s, borrow)?
    };
    Ok(out)
}

#[inline(never)]
fn binary(c: &Context<'_, '_, '_>, e: &Expr, s: State, _borrow: bool) -> Result<Flow, Diagnostic> {
    let Kind::Binary(op, a, b) = &e.kind else {
        unreachable!("selected binary expression")
    };
    let out = {
        let flow = expr(c, a, s, false)?;
        let next = continue_expr(c, copy_flow(c, &flow, b.span)?, b, false)?;
        if matches!(op, ast::Binary::And | ast::Binary::Or) {
            {
                let mut combined = flow;
                combined.extend(next);
                combined
            }
        } else {
            next
        }
    };
    Ok(out)
}

// Public List constraints follow the linker-attested declaration identity.
fn list_operation(c: &Context<'_, '_, '_>, target: &Target) -> Option<String> {
    let Target::Named(id, _) = target else {
        return None;
    };
    c.callable_name(*id)
        .and_then(|name| {
            c.standard_intrinsics
                .symbols
                .get(&(rava_source::identity::SymbolKind::Function, name.into()))
        })
        .filter(|origin| {
            matches!(&origin.key.module,
            rava_source::identity::ModuleIdentity::Standard {domain, bundle_digest}
                if domain == "Rava.List" && bundle_digest == rava_stdlib::BUNDLE_DIGEST)
        })
        .map(|origin| origin.key.name.join(" "))
}

fn list_requires_shareable(operation: Option<&str>, label: &str) -> bool {
    match operation {
        Some(
            "first items" | "items after first" | "first matching" | "first index" | "first item"
            | "last item" | "chunks",
        ) => label == "in",
        Some("paired items") => matches!(label, "left" | "right"),
        Some("accumulated states") => matches!(label, "over" | "initial"),
        _ => false,
    }
}
fn list_argument(
    c: &Context<'_, '_, '_>,
    operation: Option<&str>,
    label: &str,
    ty: &Ty,
    span: Span,
) -> Result<(), Diagnostic> {
    if operation.is_none() {
        return Ok(());
    }
    c.step(32, span)?;
    if list_requires_shareable(operation, label) && has_affine(c, ty, span)? {
        let operation = format!("Rava.List.{}", operation.unwrap());
        return Err(c.type_diagnostic(explain::operation(c, Reason::OwnershipDiscard, ty, &operation,
            "This operation needs shareable values because it can discard or retain copies of them.",
            "Transfer every resource owner with an ownership-preserving operation, or close the resources first.", span), ty, span));
    }
    Ok(())
}

#[inline(never)]
fn call(c: &Context<'_, '_, '_>, e: &Expr, s: State, _borrow: bool) -> Result<Flow, Diagnostic> {
    let Kind::Call { target, arguments } = &e.kind else {
        unreachable!("selected call")
    };
    let out = {
        let mut flow = if let Target::Local(v) = target {
            expr(c, v, s, true)?
        } else {
            vec![(Exit::Local, s)]
        };
        let operation = list_operation(c, target);
        for (label, v) in arguments {
            list_argument(c, operation.as_deref(), label, &v.ty, v.span)?;
            let pull = match target {
                Target::Primitive(n, _) => {
                    (n == "next item" && label == "from")
                        || (n == "size" && label == "of")
                        || n == "_collection_8"
                }
                Target::Named(id, _) => match c.callable_name(*id) {
                    Some(name) => c.borrowed(name, label, e.span)?,
                    None => false,
                },
                Target::Standard(intrinsic, _) => intrinsic.borrows(label),
                Target::Local(_) | Target::Adapter(..) => false,
            };
            let lossy = if let Target::Primitive(n, _) = target {
                c.step(
                    16 + (12 + 2 * rava_core::resources::OPERATIONS.len())
                        .saturating_mul(n.len() + 4),
                    e.span,
                )?;
                [
                    "new cell",
                    "write cell",
                    "checked dictionary",
                    "_query_filter",
                    "_query_join",
                    "_query_left_join",
                ]
                .contains(&n.as_str())
                    || (n == "_query_map" && !has_affine(c, &e.ty, e.span)?)
                    || n.strip_prefix("_collection_")
                        .and_then(|c| c.parse::<u32>().ok())
                        .is_some_and(rava_core::resources::discards_affine)
                    || rava_core::resources::OPERATIONS
                        .iter()
                        .find(|op| op.name == n)
                        .is_some_and(|op| rava_core::resources::discards_affine(op.code))
            } else {
                false
            };
            if lossy && has_affine(c, &v.ty, v.span)? {
                return Err(c.type_diagnostic(explain::operation(
                    c,
                    Reason::OwnershipDiscard,
                    &v.ty,
                    "collection or mutable-container operation",
                    "This operation can discard a stream owner.",
                    "Use an operation that transfers every owned stream, or close the streams before storing ordinary results.",
                    v.span,
                ), &v.ty, v.span));
            }
            if !pull {
                let raw_name = match target {
                    Target::Primitive(name, _) => name.as_str(),
                    Target::Named(id, _) => c.callable_name(*id).unwrap_or("function call"),
                    Target::Local(_) => "function value",
                    Target::Standard(_, sig) | Target::Adapter(_, sig) => sig.origins.name.as_str(),
                };
                c.step(
                    (flow.len() + 1).saturating_mul(raw_name.len() + label.len() + 8),
                    e.span,
                )?;
                let (name, action) = match target {
                    Target::Primitive(name, _) => (
                        name.clone(),
                        if name == "close stream" {
                            OwnershipAction::Close
                        } else {
                            OwnershipAction::Transfer
                        },
                    ),
                    Target::Named(id, _) => (
                        c.callable_name(*id)
                            .map_or_else(|| "function call".into(), str::to_owned),
                        OwnershipAction::Transfer,
                    ),
                    Target::Local(_) => ("function value".into(), OwnershipAction::Transfer),
                    Target::Standard(_, sig) | Target::Adapter(_, sig) => {
                        (sig.origins.name.clone(), OwnershipAction::Transfer)
                    }
                };
                for (exit, state) in &mut flow {
                    if *exit == Exit::Local {
                        state.operation = Some((e.span, format!("{name}({label}:)"), action));
                    }
                }
            }
            flow = continue_expr(c, flow, v, pull)?;
        }
        flow
    };
    Ok(out)
}

#[inline(never)]
fn function(
    c: &Context<'_, '_, '_>,
    e: &Expr,
    s: State,
    _borrow: bool,
) -> Result<Flow, Diagnostic> {
    let Kind::Function { target, captures } = &e.kind else {
        unreachable!("selected function")
    };
    let out = {
        let operation = list_operation(c, target);
        if let Ty::Function(parameters, _, _) = &e.ty {
            for (label, ty) in parameters {
                list_argument(c, operation.as_deref(), label, ty, e.span)?;
            }
        }
        for b in captures {
            if has_affine(c, &b.ty, b.span)? {
                return Err(c.binding_diagnostic(
                    explain::capture(c, b, &super::resource_noun(c, &b.ty, b.span), e.span),
                    b,
                ));
            }
        }
        // A call through a function value moves its affine arguments, so the
        // function must consume them rather than borrow them (Design 112,
        // increment 4): a work callback closes its Ports.
        if let Target::Named(index, _) = target
            && let Some(name) = c.callable_name(*index)
            && let Some(function) = c.functions.iter().flatten().find(|f| f.name == name)
        {
            for parameter in &function.parameters {
                if has_affine(c, &parameter.binding.ty, parameter.binding.span)?
                    && c.borrowed(name, &parameter.label, e.span)?
                {
                    return Err(crate::package::diagnostics::interface_mismatch(
                        name,
                        "function value",
                        "function declaration",
                        &format!("ownership of parameter `{}`", parameter.label),
                        "consumed",
                        "borrowed",
                        e.span,
                        parameter.binding.span,
                    ));
                }
            }
        }
        if let Target::Local(v) = target {
            expr(c, v, s, true)?
        } else {
            vec![(Exit::Local, s)]
        }
    };
    Ok(out)
}

#[inline(never)]
fn conditional(
    c: &Context<'_, '_, '_>,
    e: &Expr,
    s: State,
    borrow: bool,
) -> Result<Flow, Diagnostic> {
    let Kind::Conditional(cond, yes, no) = &e.kind else {
        unreachable!("selected conditional")
    };
    let out = {
        let mut out = vec![];
        for (x, s) in expr(c, cond, s, false)? {
            if x == Exit::Local {
                let mut yes_state = s.copy(c, cond.span)?;
                yes_state.branch(cond.span, "when this condition is true");
                let mut no_state = s;
                no_state.branch(cond.span, "when this condition is false");
                out.extend(expr(c, yes, yes_state, borrow)?);
                out.extend(expr(c, no, no_state, borrow)?);
            } else {
                out.push((x, s));
            }
        }
        out
    };
    Ok(out)
}

#[inline(never)]
fn matched(c: &Context<'_, '_, '_>, e: &Expr, s: State, _borrow: bool) -> Result<Flow, Diagnostic> {
    let Kind::Match {
        subject,
        arms,
        target,
    } = &e.kind
    else {
        unreachable!("selected match")
    };
    let out = {
        let initial = expr(c, subject, s, false)?;
        let mut out = vec![];
        for (exit, state) in initial {
            if exit != Exit::Local {
                out.push((exit, state));
                continue;
            }
            let mut remaining = obligations::match_classes(c, subject, arms)?
                .into_iter()
                .collect::<BTreeSet<_>>();
            for arm in arms {
                let key = obligations::pattern_key(&arm.pattern)?;
                let selected_keys = remaining
                    .iter()
                    .filter(|k| key.as_ref().is_none_or(|want| want == *k))
                    .cloned()
                    .collect::<BTreeSet<_>>();
                if selected_keys.is_empty() {
                    continue;
                }
                if arm.guard.is_none() && !arm.pattern.nested_refutable() {
                    remaining.retain(|k| !selected_keys.contains(k));
                }
                let mut selected = state.copy(c, arm.span)?;
                selected.branch(arm.span, "when this arm is selected");
                let bs = bindings(&arm.pattern);
                let ids = bs.iter().map(|b| b.id).collect::<BTreeSet<_>>();
                if matches!(&arm.pattern, Pattern::Any(_))
                    && has_affine(c, &subject.ty, subject.span)?
                {
                    let discards = if let Ok(cases) = c.cases(&subject.ty, subject.span) {
                        cases.into_iter().enumerate().any(|(i, (_, ty))| {
                            selected_keys.contains(&format!("case:{i}"))
                                && ty.is_some_and(|t| has_affine(c, &t, arm.span).unwrap_or(true))
                        })
                    } else {
                        true
                    };
                    if discards {
                        return Err(c.type_diagnostic(
                            explain::operation(
                                c,
                                Reason::OwnershipDiscard,
                                &subject.ty,
                                "wildcard match",
                                "This wildcard leaves a stream owner unnamed.",
                                "Match the case with a binding, then close or transfer its stream.",
                                arm.span,
                            ),
                            &subject.ty,
                            arm.span,
                        ));
                    }
                }
                if let Pattern::Case {
                    case,
                    payload: None,
                    ..
                } = &arm.pattern
                    && c.cases(&subject.ty, subject.span)?[*case]
                        .1
                        .as_ref()
                        .is_some_and(|t| has_affine(c, t, arm.span).unwrap_or(true))
                {
                    return Err(c.type_diagnostic(
                        explain::operation(
                            c,
                            Reason::OwnershipDiscard,
                            &subject.ty,
                            "match a variant payload",
                            "This case contains a stream owner that the pattern discards.",
                            "Bind the case payload and close or transfer its stream.",
                            arm.span,
                        ),
                        &subject.ty,
                        arm.span,
                    ));
                }
                if let Pattern::Fields(fields, _) = &arm.pattern {
                    for (field, ty, _) in c.fields(&subject.ty, subject.span)? {
                        if has_affine(c, &ty, subject.span)?
                            && !fields.iter().any(|(n, _)| n == &field)
                        {
                            return Err(c.type_diagnostic(explain::operation(
                                c,
                                Reason::OwnershipDiscard,
                                &ty,
                                "match a record",
                                format!("The pattern omits the stream owner in `{field}`."),
                                "Include this field in the pattern and close or transfer its stream.",
                                arm.span,
                            ), &ty, arm.span));
                        }
                    }
                }
                let nested = match &arm.pattern {
                    Pattern::Case {
                        case,
                        payload: Some(payload),
                        ..
                    } => match c.cases(&subject.ty, subject.span)?[*case].1.clone() {
                        Some(ty) => nested_discard(c, payload, &ty, arm.span)?,
                        None => None,
                    },
                    Pattern::Pair { .. } => nested_discard(c, &arm.pattern, &subject.ty, arm.span)?,
                    _ => None,
                };
                if let Some((ty, at)) = nested {
                    return Err(c.type_diagnostic(
                        explain::operation(
                            c,
                            Reason::OwnershipDiscard,
                            &ty,
                            "match a nested payload",
                            "This part of the pattern discards a stream owner.",
                            "Bind this part with a name and close or transfer its stream.",
                            at,
                        ),
                        &ty,
                        at,
                    ));
                }
                for b in &bs {
                    introduce(c, &mut selected, b)?;
                }
                if let Some(guard) = &arm.guard {
                    let guarded = expr(c, guard, selected.copy(c, guard.span)?, true)?;
                    let mut changes = false;
                    for (exit, state) in &guarded {
                        if *exit != Exit::Local || !state.equivalent(c, &selected, guard.span)? {
                            changes = true;
                            break;
                        }
                    }
                    if changes {
                        return Err(c.type_diagnostic(explain::operation(
                            c,
                            Reason::OwnershipGuard,
                            &subject.ty,
                            "evaluate a match guard",
                            "This guard transfers a stream that later arms may need.",
                            "Borrow the stream while testing the guard; transfer or close it inside the selected arm.",
                            guard.span,
                        ), &subject.ty, guard.span));
                    }
                }
                let body = statements(c, &arm.body, selected)?;
                check_scope(c, &body, &ids, arm.span)?;
                out.extend(body.into_iter().map(|(x, mut s)| {
                    (
                        if x == Exit::Yield(*target) {
                            s.exit = None;
                            Exit::Local
                        } else {
                            x
                        },
                        s,
                    )
                }));
            }
        }
        out
    };
    Ok(out)
}

#[inline(never)]
/// The first part of a nested pattern that drops an owner without naming it:
/// a `_`, or a case whose payload it leaves out (Design 117).
fn nested_discard(
    c: &Context<'_, '_, '_>,
    pattern: &Pattern,
    ty: &Ty,
    span: Span,
) -> Result<Option<(Ty, Span)>, Diagnostic> {
    match pattern {
        Pattern::Any(at) if has_affine(c, ty, *at)? => Ok(Some((ty.clone(), *at))),
        Pattern::Case {
            case,
            payload,
            span: at,
        } => match (payload, c.cases(ty, span)?[*case].1.clone()) {
            (Some(payload), Some(inner)) => nested_discard(c, payload, &inner, span),
            (None, Some(inner)) if has_affine(c, &inner, *at).unwrap_or(true) => {
                Ok(Some((inner, *at)))
            }
            _ => Ok(None),
        },
        Pattern::Pair { left, right, .. } => {
            let Ty::Named(name, arguments) = c.solver.resolve_checked(ty, span)? else {
                return Ok(None);
            };
            if name != "Pair" || arguments.len() != 2 {
                return Ok(None);
            }
            if let Some(found) = nested_discard(c, left, &arguments[0], span)? {
                return Ok(Some(found));
            }
            nested_discard(c, right, &arguments[1], span)
        }
        _ => Ok(None),
    }
}
fn pipeline(
    c: &Context<'_, '_, '_>,
    e: &Expr,
    s: State,
    _borrow: bool,
) -> Result<Flow, Diagnostic> {
    let Kind::Pipeline {
        initial,
        stages,
        subject,
        result,
    } = &e.kind
    else {
        unreachable!("selected pipeline")
    };
    let out = {
        let mut flow = expr(c, initial, s, false)?;
        for (b, v) in stages {
            for (x, s) in &mut flow {
                if *x == Exit::Local {
                    introduce(c, s, b)?;
                }
            }
            flow = continue_expr(c, flow, v, false)?;
            check_scope(c, &flow, &BTreeSet::from([b.id]), b.span)?;
        }
        for (x, s) in &mut flow {
            if *x == Exit::Local {
                introduce(c, s, subject)?;
            }
        }
        flow = continue_expr(c, flow, result, false)?;
        check_scope(c, &flow, &BTreeSet::from([subject.id]), subject.span)?;
        flow
    };
    Ok(out)
}

#[inline(never)]
fn repeat(c: &Context<'_, '_, '_>, e: &Expr, s: State, _borrow: bool) -> Result<Flow, Diagnostic> {
    let Kind::Repeat {
        state,
        initial,
        body,
        target,
    } = &e.kind
    else {
        unreachable!("selected repeat")
    };
    let out = {
        let mut out = vec![];
        for (x, mut s) in expr(c, initial, s, false)? {
            if x != Exit::Local {
                out.push((x, s));
                continue;
            }
            let outer = s.copy(c, e.span)?;
            introduce(c, &mut s, state)?;
            let flow = statements(c, body, s)?;
            check_scope(c, &flow, &BTreeSet::from([state.id]), state.span)?;
            for (x, mut s) in flow {
                if x == Exit::Next(*target) {
                    if !s.same_live(c, &outer, e.span)? {
                        outer.compare_work(
                            c,
                            2 * crate::package::interface::admission::btree_comparisons(
                                outer.live.len(),
                            ),
                            e.span,
                        )?;
                        let binding = outer
                            .owners
                            .get(
                                outer
                                    .live
                                    .keys()
                                    .find(|id| s.live.get(id) != outer.live.get(id))
                                    .expect("changed outer owner"),
                            )
                            .expect("outer binding");
                        return Err(c.binding_diagnostic(
                            explain::iteration(
                                c.presentation_context(),
                                binding,
                                "repeat",
                                &super::resource_noun(c, &binding.ty, e.span),
                                e.span,
                            ),
                            binding,
                        ));
                    }
                } else {
                    out.push((
                        if x == Exit::Finish(*target) {
                            s.exit = None;
                            Exit::Local
                        } else {
                            x
                        },
                        s,
                    ));
                }
            }
        }
        out
    };
    Ok(out)
}

#[inline(never)]
fn propagate(
    c: &Context<'_, '_, '_>,
    e: &Expr,
    s: State,
    _borrow: bool,
) -> Result<Flow, Diagnostic> {
    let Kind::Propagate(v, _) = &e.kind else {
        unreachable!("selected propagation")
    };
    let out = {
        let flow = expr(c, v, s, false)?;
        let mut out = copy_flow(c, &flow, e.span)?;
        for (x, s) in flow {
            if x == Exit::Local {
                let mut s = s;
                s.exit = Some((e.span, "propagation exit"));
                out.push((Exit::Return, s));
            }
        }
        out
    };
    Ok(out)
}

#[inline(never)]
fn extract(c: &Context<'_, '_, '_>, e: &Expr, s: State, _borrow: bool) -> Result<Flow, Diagnostic> {
    let Kind::Extract(v, index) = &e.kind else {
        unreachable!("selected extraction")
    };
    let out = {
        if has_affine(c, &v.ty, v.span)? {
            return Err(c.type_diagnostic(explain::operation(
                c,
                Reason::OwnershipExtraction,
                &v.ty,
                "optional extraction",
                "Optional extraction would duplicate ownership of a stream.",
                "Match the collection so the selected item and remaining elements each keep one owner.",
                e.span,
            ), &v.ty, e.span));
        }
        let flow = expr(c, v, s, false)?;
        if let Some(index) = index {
            continue_expr(c, flow, index, false)?
        } else {
            flow
        }
    };
    Ok(out)
}
