//! Recursive binary and record checking keep the general workspace off their paths.
use super::*;

type PreparedRecord = (Ty, Vec<(String, Ty, Span)>);

impl<'a> Checker<'a> {
    pub(in crate::elaboration) fn expr(
        &mut self,
        e: &ast::Expr,
        ctx: &mut Context,
        expected: Option<Ty>,
    ) -> Result<Expr, Diagnostic> {
        self.reserve_editor_expression(e, ctx, expected.as_ref())?;
        match &e.kind {
            ast::ExprKind::Binary(op, left, right) => {
                self.binary_expression(op, left, right, ctx, expected, e.span, e.written_operator())
            }
            ast::ExprKind::Record(r) => self.record_expression(r, ctx, expected, e.span),
            ast::ExprKind::Call { name, .. } if name != ast::HOLE_TEXT => {
                self.call_expression(e, ctx, expected)
            }
            _ => self.general_expression(e, ctx, expected),
        }
    }
    #[inline(never)]
    fn general_expression(
        &mut self,
        e: &ast::Expr,
        ctx: &mut Context,
        expected: Option<Ty>,
    ) -> Result<Expr, Diagnostic> {
        let span = e.span;
        if let ast::ExprKind::Deferred(d) = &e.kind
            && d.kind == "json"
        {
            return self.json_literal(d, ctx, expected, span);
        }
        if let ast::ExprKind::Deferred(d) = &e.kind
            && matches!(d.kind.as_str(), "html" | "markdown" | "jsx")
        {
            return self.markup_literal(d, ctx, expected, span);
        }
        if let ast::ExprKind::Narrative(value) = &e.kind {
            return self.narrative_expr(value, ctx, expected, span);
        }
        if let ast::ExprKind::Deferred(d) = &e.kind
            && d.milestone == 5
        {
            let factor = match d.kind.trim_end_matches('s') {
                "nanosecond" => 1u64,
                "microsecond" => 1000,
                "millisecond" => 1_000_000,
                "second" => 1_000_000_000,
                "minute" => 60_000_000_000,
                "hour" => 3_600_000_000_000,
                "day" => 86_400_000_000_000,
                "week" => 604_800_000_000_000,
                _ => {
                    return Err(crate::failures::lowered(
                        crate::failures::Check::DurationUnit,
                        "E_TYPE",
                        "R050",
                        format!("unrecognized checked duration unit {}", d.kind),
                        span,
                    ));
                }
            };
            let literal = ast::Expr::new(
                ast::ExprKind::Binary(
                    ast::Binary::Multiply,
                    Box::new(ast::Expr::new(
                        ast::ExprKind::Integer(d.value.clone()),
                        span,
                    )),
                    Box::new(ast::Expr::new(
                        ast::ExprKind::Integer(factor.to_string()),
                        span,
                    )),
                ),
                span,
            );
            let value = self.expr(&literal, ctx, Some(Ty::Int))?;
            let natural = self.internal_call(
                "_nat_literal",
                vec![("value".into(), value)],
                Ty::named("Nat", vec![]),
                0,
            );
            return Ok(self.internal_call(
                "duration",
                vec![("nanoseconds".into(), natural)],
                Ty::named("Duration", vec![]),
                0,
            ));
        }
        let (kind, ty, exits) = match &e.kind {
            ast::ExprKind::Missing(missing) => {
                self.incomplete_reads = self.incomplete_reads.saturating_add(1);
                let ty = self.solver.fresh(span)?;
                if let Some(expected) = &expected {
                    self.solver.unify(expected, &ty, span)?;
                }
                self.holes.push(diagnostics::Hole {
                    syntax: (**missing).clone(),
                    ty: ty.clone(),
                    context: ctx.clone(),
                    other_operand: None,
                });
                (Kind::Missing(missing.hole), ty, local())
            }
            ast::ExprKind::Integer(_) => (Kind::Literal(e.kind.clone()), Ty::Int, local()),
            ast::ExprKind::Number(_) => (Kind::Literal(e.kind.clone()), Ty::Number, local()),
            ast::ExprKind::String(_) => (Kind::Literal(e.kind.clone()), Ty::String, local()),
            ast::ExprKind::Bool(_) => (Kind::Literal(e.kind.clone()), Ty::Bool, local()),
            ast::ExprKind::Unit => (Kind::Literal(e.kind.clone()), Ty::Unit, local()),
            ast::ExprKind::Name(name) => {
                let binding = ctx.bindings.get(name).cloned().ok_or_else(|| {
                    if name == "it" {
                        self.no_subject(span, ctx, expected.as_ref())
                    } else {
                        self.unknown_binding(name, span, ctx, expected.as_ref())
                    }
                })?;
                self.infer_global(&binding, span)?;
                ctx.used.insert(binding.id);
                if binding.incomplete
                    || self
                        .globals
                        .get(&binding.name)
                        .is_some_and(|b| b.id == binding.id && b.incomplete)
                {
                    self.incomplete_reads = self.incomplete_reads.saturating_add(1);
                }
                (Kind::Binding(binding.clone()), binding.ty, local())
            }
            ast::ExprKind::Constructor(c) => {
                let (ty, case) = self.constructor(&c.name, c.name_span)?;
                self.constructor_origin(&ty, case, c.name_span)?;
                if let Some(expected) = &expected {
                    self.solver.unify(expected, &ty, span)?;
                }
                let payload_ty = self.cases(&ty, c.name_span)?[case].1.clone();
                let payload_count = usize::from(payload_ty.is_some());
                let payload = match (&c.payload, payload_ty) {
                    (Some(e), Some(ty)) => Some(Box::new(self.expr(e, ctx, Some(ty))?)),
                    (None, None) => None,
                    _ => {
                        let p = self.presentation(c.name_span, &[&ty], &[&c.name])?;
                        let constructor_name = p.name(&c.name)?;
                        let mut evidence = Explanation::new(Reason::PayloadArity);
                        evidence.fact(
                            FactValue::Name {
                                spelling: constructor_name.clone(),
                                namespace: "constructor".into(),
                            },
                            Some(c.name_span),
                        );
                        evidence.fact(
                            FactValue::Arity {
                                role: "payload".into(),
                                expected: payload_count,
                                actual: usize::from(c.payload.is_some()),
                            },
                            Some(span),
                        );
                        evidence.fact(
                            FactValue::ActualType(self.display_type(&ty, span)?),
                            Some(c.name_span),
                        );
                        return Err(issue(
                            "E_TYPE",
                            "R013",
                            if payload_count == 0 {
                                format!(
                                    "`{}` does not carry a value. Use it without `with`.",
                                    constructor_name
                                )
                            } else {
                                format!("`{constructor_name}` needs a value after `with`.")
                            },
                            c.name_span,
                        )
                        .explained(evidence));
                    }
                };
                let flow = payload.as_ref().map_or_else(local, |p| p.exits.clone());
                (Kind::Construct { case, payload }, ty, flow)
            }
            ast::ExprKind::Projection(p) => {
                let value = self.expr(&p.value, ctx, None)?;
                let resolved = self.solver.resolve_checked(&value.ty, p.field_span)?;
                if narrative::private_carrier(&resolved) {
                    return Err(type_diagnostics::private_carrier(
                        self.presentation_context(),
                        &resolved,
                        &p.field,
                        p.field_span,
                    ));
                }
                self.source_field_access(&value.ty, &p.field, p.field_span)?;
                let fields = self.source_fields(&value.ty, p.field_span)?;
                let ty = fields
                    .iter()
                    .find(|(name, _, _)| name == &p.field)
                    .ok_or_else(|| {
                        self.field_problem(
                            Reason::UnknownField,
                            &resolved,
                            &p.field,
                            p.field_span,
                            &fields,
                            &[],
                        )
                    })?
                    .1
                    .clone();
                let exits = value.exits.clone();
                (
                    Kind::Project(Box::new(value), p.field.clone(), p.field_span),
                    ty,
                    exits,
                )
            }
            ast::ExprKind::List(items) => {
                let element = self.solver.fresh(span)?;
                let ty = Ty::list(element.clone());
                if let Some(expected) = &expected {
                    self.solver.unify(expected, &ty, span)?;
                }
                let mut values = Vec::new();
                let mut flow = local();
                for item in items {
                    let value = self.expr_expected(
                        item,
                        ctx,
                        diagnostics::Expectation {
                            ty: element.clone(),
                            reason: diagnostics::ExpectationReason::CollectionElement,
                            origin: items.first().map(|e| e.span),
                        },
                    )?;
                    flow = sequence(&flow, &value.exits);
                    values.push(value);
                }
                (Kind::List(values), ty, flow)
            }
            ast::ExprKind::Pair(left, right) => {
                let a = self.solver.fresh(left.span)?;
                let b = self.solver.fresh(right.span)?;
                let ty = Ty::pair(a.clone(), b.clone());
                if let Some(expected) = &expected {
                    self.solver.unify(expected, &ty, span)?;
                }
                let left = self.expr(left, ctx, Some(a))?;
                let right = self.expr(right, ctx, Some(b))?;
                let flow = sequence(&left.exits, &right.exits);
                (Kind::Pair(Box::new(left), Box::new(right)), ty, flow)
            }
            ast::ExprKind::Unary(op, inner) => {
                let value = self.expr(
                    inner,
                    ctx,
                    if *op == ast::Unary::Not {
                        Some(Ty::Bool)
                    } else {
                        None
                    },
                )?;
                if *op != ast::Unary::Not {
                    self.require_for(
                        value.ty.clone(),
                        Requirement::Numeric,
                        span,
                        if *op == ast::Unary::Negate {
                            "negation"
                        } else {
                            "unary plus"
                        },
                        Some(value.span),
                    );
                }
                let ty = value.ty.clone();
                let flow = value.exits.clone();
                (Kind::Unary(*op, Box::new(value)), ty, flow)
            }
            ast::ExprKind::Call {
                name, arguments, ..
            } if name == ast::HOLE_TEXT => {
                let hole = &arguments[0].value;
                let value = self.expr(hole, ctx, None)?;
                let written = match &hole.kind {
                    ast::ExprKind::Name(written) => written.as_str(),
                    _ => "",
                };
                let value = self.hole_text(value, written)?;
                (value.kind, Ty::String, value.exits)
            }
            ast::ExprKind::Call { .. } => return self.call_expression(e, ctx, expected),
            ast::ExprKind::FunctionRef { name, name_span } => {
                let (mut target, mut sig) = self.callable(name, *name_span, ctx)?;
                if let Target::Standard(intrinsic, _) = &target
                    && intrinsic.operation == rava_core::CollectionOp::HttpServe
                {
                    let handler = expected.as_ref().and_then(|ty| match ty {
                        Ty::Function(params, _, _) => params.iter().find(|(label, _)| label == "handling").map(|(_, ty)| ty.clone()),
                        _ => None,
                    }).ok_or_else(|| {
                        let ty = Ty::Function(sig.parameters.clone(), Box::new(sig.result.clone()), sig.effects);
                        let mut diagnostic = type_diagnostics::undetermined(self.presentation_context(), &ty, &["handling".into()], span);
                        diagnostic.notes.push("Give this serving function an explicit Function type, including its handler and effects, or call serve directly.".into());
                        diagnostic
                    })?;
                    sig = self.http_serving_signature(intrinsic, sig, &handler, span)?;
                    target = Target::Standard(intrinsic.clone(), sig.clone());
                }
                let ty = Ty::Function(sig.parameters, Box::new(sig.result), sig.effects);
                if let Target::Local(value) = target {
                    (value.kind, ty, value.exits)
                } else {
                    (
                        Kind::Function {
                            target,
                            captures: Vec::new(),
                        },
                        ty,
                        local(),
                    )
                }
            }
            ast::ExprKind::Lambda(f) => {
                let mut sig = self.signature(f, &ctx.generic_names)?;
                sig.rigids = ctx.rigids.clone();
                sig.generic_names = ctx.generic_names.keys().cloned().collect();
                let index = self.functions.len();
                self.functions.push(None);
                self.signatures.push(Ok(sig.clone()));
                let mut inner = ctx.clone();
                inner.source_origin = self.derived_origin(&ctx.source_origin, true, f.span)?;
                inner.depth += 1;
                inner.bindings.remove("it");
                inner.locals.clear();
                inner.used.clear();
                inner.result = sig.result.clone();
                inner.return_expectation = Some(diagnostics::Expectation::returns(
                    sig.result.clone(),
                    "this function",
                    f.result_span,
                ));
                inner.effects = sig.effects;
                inner.in_guard = false;
                inner.yield_target = None;
                inner.control_origins.clear();
                inner.repeats.clear();
                inner.fors.clear();
                let outer: Vec<_> = inner.bindings.values().cloned().collect();
                let parameters = self.bind_parameters(f, &sig, &mut inner);
                let (body, exits) = self.statements(&f.statements, &mut inner)?;
                if exits.contains(&Exit::Local) {
                    return Err(control_diagnostics::completion(
                        self.presentation_context(),
                        "this function",
                        &self.solver.resolve_checked(&sig.result, span)?,
                        span,
                        Some(f.result_span),
                        control_diagnostics::Completion::Function,
                    ));
                }
                let mut seen = BTreeSet::new();
                let captures: Vec<_> = outer
                    .into_iter()
                    .filter(|b| inner.used.contains(&b.id) && seen.insert(b.id))
                    .collect();
                for binding in &captures {
                    ctx.used.insert(binding.id);
                }
                let ty = Ty::Function(
                    sig.parameters.clone(),
                    Box::new(sig.result.clone()),
                    sig.effects,
                );
                self.functions[index] = Some(Function {
                    source_origin: inner.source_origin,
                    name: format!("lambda_{index}"),
                    span: f.span,
                    signature: sig.clone(),
                    parameters,
                    captures: captures.clone(),
                    body,
                    lambda: true,
                });
                (
                    Kind::Function {
                        target: Target::Named(
                            index,
                            sig.rigids.iter().map(|i| self.rigid(*i)).collect(),
                        ),
                        captures,
                    },
                    ty,
                    local(),
                )
            }
            ast::ExprKind::Conditional { condition, yes, no } => {
                let condition = self.expr_expected(
                    condition,
                    ctx,
                    diagnostics::Expectation {
                        ty: Ty::Bool,
                        reason: diagnostics::ExpectationReason::Condition("This condition".into()),
                        origin: Some(condition.span),
                    },
                )?;
                let result = expected.clone().unwrap_or(self.solver.fresh(span)?);
                let yes = self.expr(yes, ctx, Some(result.clone()))?;
                let no = self.expr_expected(
                    no,
                    ctx,
                    diagnostics::Expectation {
                        ty: result.clone(),
                        reason: diagnostics::ExpectationReason::Branch(
                            ctx.producing
                                .clone()
                                .unwrap_or_else(|| "this conditional".into()),
                        ),
                        origin: Some(yes.span),
                    },
                )?;
                let branches = yes.exits.union(&no.exits).copied().collect();
                let exits = sequence(&condition.exits, &branches);
                (
                    Kind::Conditional(Box::new(condition), Box::new(yes), Box::new(no)),
                    result,
                    exits,
                )
            }
            ast::ExprKind::Match { subject, arms } => {
                let subject = self.expr(subject, ctx, None)?;
                let result = expected.clone().unwrap_or(self.solver.fresh(span)?);
                let target = self.target();
                let mut converted = Vec::new();
                let mut exits = BTreeSet::new();
                let mut covered = BTreeSet::new();
                let mut complete = false;
                // Arms that nest a refutable pattern are covered by the
                // pattern matrix (Design 117); the others keep the key check.
                let nested = arms
                    .iter()
                    .any(|arm| coverage::nested_refutable(&arm.pattern));
                let mut rows = Vec::new();
                let mut work = 0;
                for (arm_index, arm) in arms.iter().enumerate() {
                    let mut inner = ctx.clone();
                    inner.depth += 1;
                    inner.locals.clear();
                    inner.yield_target = Some((target, result.clone()));
                    inner.control_origins.insert(
                        target,
                        ControlOrigin {
                            state: None,
                            result: self.solver.expectation_origin(&result),
                        },
                    );
                    let (pattern, key) = self.pattern(&arm.pattern, &subject.ty, &mut inner)?;
                    if nested {
                        let space = Checker::space(&pattern)?;
                        if self
                            .useful(
                                &rows,
                                std::slice::from_ref(&space),
                                std::slice::from_ref(&subject.ty),
                                &mut work,
                                subject.span,
                            )?
                            .is_none()
                        {
                            let covered =
                                self.covered_keys(&rows, &subject.ty, &mut work, subject.span)?;
                            return Err(control_diagnostics::unreachable_arm(
                                self.presentation_context(),
                                &self.solver.resolve_checked(&subject.ty, subject.span)?,
                                arm.pattern.span,
                                &self
                                    .coverage(&subject.ty, &covered, subject.span)?
                                    .alternatives
                                    .unwrap_or_default()
                                    .iter()
                                    .filter(|(key, _, _)| covered.contains(key))
                                    .map(|(_, name, _)| {
                                        self.presentation(arm.pattern.span, &[], &[name])?
                                            .name(name)
                                    })
                                    .collect::<Result<Vec<_>, Diagnostic>>()?,
                                &arms[..arm_index]
                                    .iter()
                                    .filter(|a| a.guard.is_none())
                                    .map(|a| a.pattern.span)
                                    .collect::<Vec<_>>(),
                            ));
                        }
                        if arm.guard.is_none() {
                            rows.push(vec![space]);
                        }
                    } else if complete || key.as_ref().is_some_and(|k| covered.contains(k)) {
                        return Err(control_diagnostics::unreachable_arm(
                            self.presentation_context(),
                            &self.solver.resolve_checked(&subject.ty, subject.span)?,
                            arm.pattern.span,
                            &self
                                .coverage(&subject.ty, &covered, subject.span)?
                                .alternatives
                                .unwrap_or_default()
                                .iter()
                                .filter(|(key, _, _)| covered.contains(key))
                                .map(|(_, name, _)| {
                                    self.presentation(arm.pattern.span, &[], &[name])?
                                        .name(name)
                                })
                                .collect::<Result<Vec<_>, Diagnostic>>()?,
                            &arms[..arm_index]
                                .iter()
                                .filter(|a| a.guard.is_none())
                                .map(|a| a.pattern.span)
                                .collect::<Vec<_>>(),
                        ));
                    }
                    if arm.guard.is_none() && !nested {
                        if let Some(key) = key {
                            covered.insert(key);
                        } else {
                            complete = true;
                        }
                        complete |= self
                            .coverage(&subject.ty, &covered, subject.span)?
                            .complete();
                    }
                    let guard = if let Some(g) = &arm.guard {
                        inner.in_guard = true;
                        inner.pure_context = Some("this guard".into());
                        let value = self.expr_expected(
                            g,
                            &mut inner,
                            diagnostics::Expectation {
                                ty: Ty::Bool,
                                reason: diagnostics::ExpectationReason::Condition(
                                    "This guard".into(),
                                ),
                                origin: Some(arm.pattern.span),
                            },
                        )?;
                        inner.in_guard = ctx.in_guard;
                        inner.pure_context = ctx.pure_context.clone();
                        Some(value)
                    } else {
                        None
                    };
                    let (body, flow) = self.statements(&arm.statements, &mut inner)?;
                    if flow.contains(&Exit::Local) {
                        return Err(control_diagnostics::completion(
                            self.presentation_context(),
                            ctx.producing.as_deref().unwrap_or("this match"),
                            &self.solver.resolve_checked(&result, span)?,
                            arm.span,
                            self.solver.expectation_origin(&result),
                            control_diagnostics::Completion::Arm,
                        ));
                    }
                    exits.extend(flow);
                    if let Some(g) = &guard {
                        exits.extend(g.exits.iter().copied().filter(|e| *e != Exit::Local));
                    }
                    ctx.used.extend(inner.used);
                    converted.push(Arm {
                        pattern,
                        guard,
                        body,
                        span: arm.span,
                    });
                }
                if nested {
                    if let Some(witness) = self.useful(
                        &rows,
                        &[coverage::Space::Any],
                        std::slice::from_ref(&subject.ty),
                        &mut work,
                        subject.span,
                    )? {
                        let covered =
                            self.covered_keys(&rows, &subject.ty, &mut work, subject.span)?;
                        let mut coverage = self.coverage(&subject.ty, &covered, subject.span)?;
                        coverage.witness = witness.into_iter().next();
                        return Err(
                            self.missing_cases(&subject, arms, &result, ctx, span, coverage)
                        );
                    }
                } else if !complete {
                    let coverage = self.coverage(&subject.ty, &covered, subject.span)?;
                    return Err(self.missing_cases(&subject, arms, &result, ctx, span, coverage));
                }
                let has_value = exits.remove(&Exit::Yield(target));
                if has_value {
                    exits.insert(Exit::Local);
                }
                let exits = sequence(&subject.exits, &exits);
                (
                    Kind::Match {
                        subject: Box::new(subject),
                        arms: converted,
                        target,
                    },
                    if has_value { result } else { Ty::Never },
                    exits,
                )
            }
            ast::ExprKind::Pipeline {
                initial,
                stages,
                result,
            } => {
                let initial = self.expr(initial, ctx, None)?;
                let mut flow = initial.exits.clone();
                let mut current = initial.ty.clone();
                let mut typed = Vec::new();
                let mut inner = ctx.clone();
                inner.depth += 1;
                let mut previous = initial.span;
                for stage in stages {
                    if !flow.contains(&Exit::Local) {
                        return Err(control_diagnostics::unreachable_pipeline(
                            stage.span, previous,
                        ));
                    }
                    let binding = self.binding("it", current.clone(), stage.span);
                    inner.insert_binding("it".into(), binding.clone());
                    let value = self.expr(stage, &mut inner, None)?;
                    current = value.ty.clone();
                    flow = sequence(&flow, &value.exits);
                    previous = stage.span;
                    typed.push((binding, value));
                }
                if !flow.contains(&Exit::Local) {
                    return Err(control_diagnostics::unreachable_pipeline(
                        result.span,
                        previous,
                    ));
                }
                let subject = self.binding("it", current, result.span);
                inner.insert_binding("it".into(), subject.clone());
                let result = self.expr(result, &mut inner, expected.clone())?;
                flow = sequence(&flow, &result.exits);
                ctx.used.extend(inner.used);
                let ty = if flow.contains(&Exit::Local) {
                    result.ty.clone()
                } else {
                    Ty::Never
                };
                (
                    Kind::Pipeline {
                        initial: Box::new(initial),
                        stages: typed,
                        subject,
                        result: Box::new(result),
                    },
                    ty,
                    flow,
                )
            }
            ast::ExprKind::Repeat(r) => {
                let initial = self.expr(&r.initial, ctx, None)?;
                let state = self.binding(&r.state, initial.ty.clone(), r.state_span);
                let output = expected.clone().unwrap_or(self.solver.fresh(span)?);
                let target = self.target();
                let mut inner = ctx.clone();
                inner.depth += 1;
                inner.locals = BTreeSet::from([r.state.clone()]);
                inner.insert_binding(r.state.clone(), state.clone());
                inner.yield_target = None;
                inner.control_origins.insert(
                    target,
                    ControlOrigin {
                        state: Some(r.initial.span),
                        result: self.solver.expectation_origin(&output),
                    },
                );
                inner
                    .repeats
                    .push((target, state.ty.clone(), output.clone()));
                let (body, mut flow) = self.statements(&r.statements, &mut inner)?;
                if flow.contains(&Exit::Local) {
                    return Err(control_diagnostics::completion(
                        self.presentation_context(),
                        "this repeat",
                        &self.solver.resolve_checked(&output, span)?,
                        r.state_span,
                        self.solver.expectation_origin(&output),
                        control_diagnostics::Completion::Repeat,
                    ));
                }
                flow.remove(&Exit::Next(target));
                let has_value = flow.remove(&Exit::Finish(target));
                if has_value {
                    flow.insert(Exit::Local);
                }
                ctx.used.extend(inner.used);
                let flow = sequence(&initial.exits, &flow);
                (
                    Kind::Repeat {
                        state,
                        initial: Box::new(initial),
                        body,
                        target,
                    },
                    if has_value { output } else { Ty::Never },
                    flow,
                )
            }
            ast::ExprKind::Propagate(value) => {
                if ctx.in_guard {
                    return Err(control_diagnostics::guard_transfer(
                        span,
                        ctx.pure_context.as_deref().unwrap_or("this guard"),
                    ));
                }
                let result = self.solver.resolve_checked(&ctx.result, span)?;
                let Ty::Named(name, args) = &result else {
                    return Err(control_diagnostics::propagation_target(
                        self.presentation_context(),
                        &result,
                        span,
                        ctx,
                    ));
                };
                if name != "Outcome" {
                    return Err(control_diagnostics::propagation_target(
                        self.presentation_context(),
                        &result,
                        span,
                        ctx,
                    ));
                }
                let success = self.solver.fresh(span)?;
                let outcome = Ty::outcome(success.clone(), args[1].clone());
                let value = self.expr_expected(
                    value,
                    ctx,
                    diagnostics::Expectation {
                        ty: outcome,
                        reason: diagnostics::ExpectationReason::Propagation,
                        origin: ctx.return_expectation.as_ref().and_then(|e| e.origin),
                    },
                )?;
                let mut flow = value.exits.clone();
                flow.insert(Exit::Return);
                (Kind::Propagate(Box::new(value), result), success, flow)
            }
            ast::ExprKind::Extract(extract) => {
                let element = self.solver.fresh(span)?;
                let index = extract
                    .index
                    .as_ref()
                    .map(|i| {
                        self.expr(i, ctx, Some(Ty::named("Index", vec![])))
                            .map(Box::new)
                    })
                    .transpose()?;
                let value = self.expr(&extract.input, ctx, Some(Ty::list(element.clone())))?;
                let flow = index
                    .as_ref()
                    .map_or_else(|| value.exits.clone(), |i| sequence(&i.exits, &value.exits));
                (
                    Kind::Extract(Box::new(value), index),
                    Ty::option(element),
                    flow,
                )
            }
            _ => {
                return Err(crate::failures::internal(
                    crate::failures::Check::InternalSyntaxReachedSourceChecking,
                    "R068",
                    span,
                ));
            }
        };
        self.complete_expression(kind, ty, exits, span, expected)
    }
    // A call's signature/argument workspace belongs only to call expressions.
    // Keeping it off the general recursive path preserves ordinary thread stacks.
    #[inline(never)]
    fn call_expression(
        &mut self,
        e: &ast::Expr,
        ctx: &mut Context,
        expected: Option<Ty>,
    ) -> Result<Expr, Diagnostic> {
        let ast::ExprKind::Call {
            name,
            name_span,
            arguments,
        } = &e.kind
        else {
            unreachable!("call expression dispatch")
        };
        let span = e.span;
        self.retain_editor_call(**name_span, span, expected.as_ref(), ctx);
        for argument in arguments {
            let origin = argument.span.join(argument.value.span).map_err(|_| {
                crate::failures::internal(
                    crate::failures::Check::CallArgumentSpansReferToDifferentSourceRevisions,
                    "R068",
                    argument.span,
                )
            })?;
            self.argument_origins
                .push((span, argument.label.clone(), origin));
        }
        let (mut target, mut sig) = if let Some((_, bridge)) = self
            .standard_intrinsics
            .adapter_calls
            .iter()
            .find(|(at, _)| *at == **name_span)
        {
            let bridge = Box::new(bridge.clone());
            let signature = self.bridge_signature(&bridge)?;
            (Target::Adapter(bridge, signature.clone()), signature)
        } else if let Some((_, intrinsic)) = self
            .standard_intrinsics
            .iter()
            .find(|(at, _)| *at == **name_span)
        {
            let intrinsic = intrinsic.clone();
            let signature = self.standard_signature(&intrinsic, **name_span)?;
            (Target::Standard(intrinsic, signature.clone()), signature)
        } else {
            self.callable(name, **name_span, ctx)?
        };
        let serving = matches!(&target,Target::Standard(op,_) if op.operation==rava_core::CollectionOp::HttpServe);
        if !serving && (sig.effects & !ctx.effects != 0 || ctx.in_guard && sig.effects != 0) {
            return Err(type_diagnostics::required_effects(
                self.presentation_context(),
                name,
                sig.effects,
                ctx.effects,
                span,
                ctx.effects_origin,
                sig.origins.effects,
                if ctx.in_guard {
                    Some(
                        ctx.pure_context
                            .as_deref()
                            .unwrap_or("this pure expression"),
                    )
                } else {
                    None
                },
            ));
        }
        if let Some(expected) = &expected {
            self.solver
                .unify(expected, &sig.result, span)
                .map_err(|mut diagnostic| {
                    if let Some(origin) = sig.origins.result {
                        let p = presentation::rendered!(self.presentation(
                            span,
                            &[&sig.result],
                            &[name]
                        ));
                        let name = presentation::rendered!(p.name(name));
                        diagnostic.labels.push(rava_source::Label {
                            span: origin,
                            primary: false,
                            message: format!(
                                "`{name}` returns {}.",
                                presentation::rendered!(p.ty(&sig.result))
                            ),
                        });
                        if let Some(e) = &mut diagnostic.explanation {
                            e.fact(
                                rava_source::diagnostic::FactValue::ActualType(
                                    presentation::rendered!(p.ty(&sig.result)),
                                ),
                                Some(origin),
                            );
                        }
                    }
                    diagnostic
                })?;
        }
        let (checked_arguments, flow) = self.arguments(arguments, &sig, ctx, span)?;
        if serving {
            let handler = checked_arguments
                .iter()
                .find(|(label, _)| label == "handling")
                .expect("checked argument");
            if let Target::Standard(intrinsic, _) = &target {
                let concrete = self.solver.resolve_checked(&handler.1.ty, handler.1.span)?;
                // The generic library wrapper is checked once with its rigid H. User
                // calls must already expose their handler's concrete function type.
                if matches!(concrete, Ty::Function(..))
                    || self
                        .standard_intrinsics
                        .http_serving_intrinsic(name)
                        .is_some()
                {
                    sig = self.http_serving_signature(intrinsic, sig, &concrete, span)?;
                }
                target = Target::Standard(intrinsic.clone(), sig.clone());
            }
            if sig.effects & !ctx.effects != 0 || ctx.in_guard && sig.effects != 0 {
                return Err(type_diagnostics::required_effects(
                    self.presentation_context(),
                    name,
                    sig.effects,
                    ctx.effects,
                    span,
                    ctx.effects_origin,
                    sig.origins.effects,
                    None,
                ));
            }
        }
        if matches!(target, Target::Named(..))
            && self.standard_intrinsics.is_json_pointer_function(name)
            && let Some(argument) = arguments.iter().find(|a| a.label == "pointer")
            && let ast::ExprKind::String(value) = &argument.value.kind
        {
            document_diagnostics::check_json_pointer(value, argument.value.span)?;
        }
        self.complete_expression(
            Kind::Call {
                target,
                arguments: checked_arguments,
            },
            sig.result,
            flow,
            span,
            expected,
        )
    }

    #[inline(never)]
    fn record_expression(
        &mut self,
        r: &ast::RecordExpr,
        ctx: &mut Context,
        expected: Option<Ty>,
        span: Span,
    ) -> Result<Expr, Diagnostic> {
        let (kind, ty, exits) = {
            let (ty, fields) = self.prepare_record(r, expected.as_ref(), span)?;
            let mut seen = BTreeSet::new();
            let mut values = Vec::new();
            let mut flow = local();
            for a in &r.fields {
                let expectation = self.prepare_record_field(r, a, &ty, &fields, &mut seen, span)?;
                let value = self.expr_expected(&a.value, ctx, expectation)?;
                self.field_origin(&ty, &a.label, a.span)?;
                flow = sequence(&flow, &value.exits);
                values.push((a.label.clone(), value));
            }
            self.complete_record_fields(r, &ty, &fields, &seen, span)?;
            (Kind::Record(values), ty, flow)
        };
        self.complete_expression(kind, ty, exits, span, expected)
    }

    #[inline(never)]
    fn prepare_record(
        &mut self,
        r: &ast::RecordExpr,
        expected: Option<&Ty>,
        span: Span,
    ) -> Result<PreparedRecord, Diagnostic> {
        let ty = if narrative::constructible_record(&r.name)
            || rava_core::resources::shape(&r.name)
                .is_some_and(|s| s.kind == "record" && s.constructible)
        {
            let mut args = Vec::new();
            for _ in 0..builtin_arity(&r.name).expect("record arity") {
                args.push(self.solver.fresh(span)?);
            }
            Ty::named(&r.name, args)
        } else if let Some(alias) = self.aliases.get(&r.name) {
            self.resolve_type(&alias.target, &BTreeMap::new())?
        } else if let Some(arity) = self.imported_record_arity(&r.name) {
            // A record admitted from a package interface; access is checked below.
            let mut args = Vec::new();
            for _ in 0..arity {
                args.push(self.solver.fresh(span)?);
            }
            Ty::Named(r.name.clone(), args)
        } else {
            let Some(Declaration::Record(declaration)) = self.declarations.get(&r.name) else {
                return Err(type_diagnostics::record_required(
                    self.presentation_context(),
                    &r.name,
                    r.name_span,
                    self.declarations.get(&r.name).map(Declaration::span),
                ));
            };
            let arity = declaration.generics.len();
            let mut args = Vec::new();
            for _ in 0..arity {
                args.push(self.solver.fresh(span)?);
            }
            Ty::Named(r.name.clone(), args)
        };
        if let Some(expected) = expected {
            self.solver.unify(expected, &ty, span)?;
        }
        let fields = self.source_construction(&ty, span)?;
        self.type_origin(&r.name, r.name_span, &BTreeMap::new())?;
        Ok((ty, fields))
    }

    #[inline(never)]
    fn prepare_record_field(
        &self,
        r: &ast::RecordExpr,
        a: &ast::Argument,
        ty: &Ty,
        fields: &[(String, Ty, Span)],
        seen: &mut BTreeSet<String>,
        span: Span,
    ) -> Result<diagnostics::Expectation, Diagnostic> {
        let (_, field_ty, _) = fields
            .iter()
            .find(|(name, _, _)| name == &a.label)
            .ok_or_else(|| {
                self.field_problem(
                    Reason::UnknownField,
                    ty,
                    &a.label,
                    a.span,
                    fields,
                    &r.fields.iter().map(|f| f.label.clone()).collect::<Vec<_>>(),
                )
            })?;
        if !seen.insert(a.label.clone()) {
            return Err(self.field_problem(
                Reason::DuplicateField,
                ty,
                &a.label,
                a.span,
                fields,
                &r.fields.iter().map(|f| f.label.clone()).collect::<Vec<_>>(),
            ));
        }
        Ok(diagnostics::Expectation {
            ty: field_ty.clone(),
            reason: diagnostics::ExpectationReason::Field {
                owner: self.display_type(ty, span)?,
                field: a.label.clone(),
            },
            origin: fields
                .iter()
                .find(|(name, _, _)| name == &a.label)
                .map(|(_, _, at)| *at),
        })
    }

    #[inline(never)]
    fn complete_record_fields(
        &self,
        r: &ast::RecordExpr,
        ty: &Ty,
        fields: &[(String, Ty, Span)],
        seen: &BTreeSet<String>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if let Some((name, _, _)) = fields.iter().find(|(name, _, _)| !seen.contains(name)) {
            return Err(self.field_problem(
                Reason::MissingFields,
                ty,
                name,
                span,
                fields,
                &r.fields.iter().map(|f| f.label.clone()).collect::<Vec<_>>(),
            ));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn binary_expression(
        &mut self,
        op: &ast::Binary,
        left: &ast::Expr,
        right: &ast::Expr,
        ctx: &mut Context,
        expected: Option<Ty>,
        span: Span,
        written: Option<&str>,
    ) -> Result<Expr, Diagnostic> {
        let operation = diagnostics::written_operator(*op, written);
        let logical = matches!(op, ast::Binary::And | ast::Binary::Or);
        // A whole-number literal takes the type of the other operand, so when
        // only the left side is such a literal, the right side is typed first. Evaluation
        // still follows the written order.
        // One path for both orders keeps this recursive frame small: each nesting level of an
        // expression passes through it.
        let right_first = !logical && whole_literal(left) && !whole_literal(right);
        let (first, second) = if right_first {
            (right, left)
        } else {
            (left, right)
        };
        let first = self.expr(first, ctx, logical.then_some(Ty::Bool))?;
        let second = self.expr_expected(
            second,
            ctx,
            diagnostics::Expectation {
                ty: first.ty.clone(),
                reason: diagnostics::ExpectationReason::Operand(operation.clone()),
                origin: Some(first.span),
            },
        )?;
        let (left, right) = if right_first {
            (second, first)
        } else {
            (first, second)
        };
        if let (Kind::Binding(binding), Kind::Missing(hole)) = (&left.kind, &right.kind)
            && let Some(gap) = self
                .holes
                .iter_mut()
                .rev()
                .find(|h| h.syntax.hole == *hole && h.syntax.anchor == right.span)
        {
            gap.other_operand = Some(binding.id);
        }
        // `+` joins two Strings.
        if *op == ast::Binary::Add
            && matches!(self.solver.resolve_checked(&left.ty, span)?, Ty::String)
        {
            let flow = sequence(&left.exits, &right.exits);
            let joined = self.internal_call(
                "concatenate",
                vec![("left".into(), left), ("right".into(), right)],
                Ty::String,
                0,
            );
            return self.complete_expression(joined.kind, Ty::String, flow, span, expected);
        }
        let composition = if *op == ast::Binary::Add {
            match self.solver.resolve_checked(&left.ty, span)? {
                Ty::Named(ref name, _) if name == "Text" => Some(("Text", 469, "from")),
                Ty::Named(ref name, _) if name == "Markdown" => Some(("Markdown", 470, "children")),
                Ty::Named(ref name, _) if name == "Html" => Some(("Html", 90, "children")),
                Ty::Named(ref name, _) if name == "Ui" => Some(("Ui", 84, "children")),
                _ => None,
            }
        } else {
            None
        };
        if let Some((name, code, label)) = composition {
            let ty = Ty::named(name, vec![]);
            let flow = sequence(&left.exits, &right.exits);
            let pieces = Expr {
                kind: Kind::List(vec![left, right]),
                ty: Ty::list(ty.clone()),
                span,
                exits: flow.clone(),
            };
            let joined = self.internal_call(
                &format!("_collection_{code}"),
                vec![(label.into(), pieces)],
                ty.clone(),
                0,
            );
            return self.complete_expression(joined.kind, ty, flow, span, expected);
        }
        let ty = match op {
            ast::Binary::Add | ast::Binary::Subtract | ast::Binary::Multiply => {
                self.require_for(
                    left.ty.clone(),
                    if *op == ast::Binary::Subtract {
                        Requirement::Numeric
                    } else {
                        Requirement::Additive
                    },
                    span,
                    &operation,
                    Some(left.span),
                );
                left.ty.clone()
            }
            ast::Binary::Divide => {
                self.require_for(
                    left.ty.clone(),
                    Requirement::Numeric,
                    span,
                    &operation,
                    Some(left.span),
                );
                Ty::outcome(Ty::Number, Ty::named("ArithmeticIssue", vec![]))
            }
            ast::Binary::Equal | ast::Binary::Unequal => {
                self.require_for(
                    left.ty.clone(),
                    Requirement::Equality,
                    span,
                    &operation,
                    Some(left.span),
                );
                Ty::Bool
            }
            ast::Binary::And | ast::Binary::Or => Ty::Bool,
            _ => {
                self.require_for(
                    left.ty.clone(),
                    Requirement::Order,
                    span,
                    &operation,
                    Some(left.span),
                );
                Ty::Bool
            }
        };
        let flow = if matches!(op, ast::Binary::And | ast::Binary::Or) {
            let mut f = left.exits.clone();
            f.extend(&right.exits);
            f
        } else {
            sequence(&left.exits, &right.exits)
        };
        self.complete_expression(
            Kind::Binary(*op, Box::new(left), Box::new(right)),
            ty,
            flow,
            span,
            expected,
        )
    }
    fn complete_expression(
        &mut self,
        kind: Kind,
        ty: Ty,
        exits: BTreeSet<Exit>,
        span: Span,
        expected: Option<Ty>,
    ) -> Result<Expr, Diagnostic> {
        self.solver.check_size(&ty, span)?;
        let result = Expr {
            kind,
            ty,
            span,
            exits,
        };
        if let Some(expected) = expected {
            self.coerce(result, &expected)
        } else {
            Ok(result)
        }
    }
}

/// A whole-number literal, possibly negated, as written in the source.
fn whole_literal(value: &ast::Expr) -> bool {
    match &value.kind {
        ast::ExprKind::Integer(_) => true,
        ast::ExprKind::Unary(ast::Unary::Negate, inner) => whole_literal(inner),
        _ => false,
    }
}
