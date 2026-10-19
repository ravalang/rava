//! Recursive suites retain only their sequence and prepared loop owners.
use super::*;

struct PreparedForEach {
    input: Expr,
    target: usize,
    inner: Context,
    item: Binding,
    index: Option<(Binding, bool)>,
}

impl<'a> Checker<'a> {
    pub(in crate::elaboration) fn statements(
        &mut self,
        source: &[ast::Statement],
        ctx: &mut Context,
    ) -> Result<(Vec<Statement>, BTreeSet<Exit>), Diagnostic> {
        let mut body = Vec::new();
        let mut flow = local();
        for (statement_index, statement) in source.iter().enumerate() {
            if !flow.contains(&Exit::Local) {
                return Err(control_diagnostics::unreachable_statement(
                    statement.span(),
                    statement_index.checked_sub(1).map(|i| source[i].span()),
                ));
            }
            let (statement, exits) = match statement {
                ast::Statement::ForEach(loop_) => self.for_each_statement(loop_, ctx),
                _ => self.non_loop_statement(statement, ctx),
            }?;
            flow = sequence(&flow, &exits);
            body.push(statement);
        }
        Ok((body, flow))
    }

    #[inline(never)]
    fn non_loop_statement(
        &mut self,
        statement: &ast::Statement,
        ctx: &mut Context,
    ) -> Result<(Statement, BTreeSet<Exit>), Diagnostic> {
        Ok(match statement {
            ast::Statement::Let {
                name,
                span,
                annotation,
                value,
            } => {
                if !ctx.locals.insert(name.clone()) {
                    return Err(type_diagnostics::duplicate(
                        self.presentation_context(),
                        name,
                        "binding",
                        *span,
                        ctx.bindings.get(name).map(|b| b.span),
                        "E_SCOPE",
                        "R017",
                    ));
                }
                let expected = annotation
                    .as_ref()
                    .map(|t| self.resolve_type(t, &ctx.generic_names))
                    .transpose()?;
                let incomplete_before = self.incomplete_reads;
                let prior = ctx.producing.replace(name.clone());
                let checked = if let Some(ty) = expected {
                    self.expr_expected(
                        value,
                        ctx,
                        diagnostics::Expectation {
                            ty,
                            reason: diagnostics::ExpectationReason::Annotation(name.clone()),
                            origin: annotation.as_ref().and_then(diagnostics::type_span),
                        },
                    )
                } else {
                    self.expr(value, ctx, None)
                };
                ctx.producing = prior;
                let value = checked?;
                let mut binding = self.binding(name, value.ty.clone(), *span);
                if self.incomplete_reads > incomplete_before {
                    binding.incomplete = true;
                    if let Some(last) = self.editor_bindings.as_mut().and_then(|b| b.last_mut()) {
                        last.incomplete = true;
                    }
                }
                let exits = value.exits.clone();
                if exits.contains(&Exit::Local) {
                    ctx.insert_binding(name.clone(), binding.clone());
                }
                (Statement::Let(binding, value), exits)
            }
            ast::Statement::Return(value) => {
                let expectation =
                    ctx.return_expectation
                        .clone()
                        .unwrap_or(diagnostics::Expectation {
                            ty: ctx.result.clone(),
                            reason: diagnostics::ExpectationReason::Return("this function".into()),
                            origin: None,
                        });
                let value = self.expr_expected(value, ctx, expectation)?;
                let mut exits = value.exits.clone();
                if exits.remove(&Exit::Local) {
                    exits.insert(Exit::Return);
                }
                (Statement::Return(value), exits)
            }
            ast::Statement::Yield(value) => {
                let (target, ty) = ctx.yield_target.clone().ok_or_else(|| {
                    control_diagnostics::exit_target(
                        self.presentation_context(),
                        "yield",
                        "match arm or pipeline",
                        value.span,
                        ctx,
                    )
                })?;
                let value = self.expr_expected(
                    value,
                    ctx,
                    diagnostics::Expectation {
                        ty,
                        reason: diagnostics::ExpectationReason::Branch(
                            ctx.producing.clone().unwrap_or_else(|| "this match".into()),
                        ),
                        origin: ctx
                            .control_origins
                            .get(&target)
                            .and_then(|o| o.result)
                            .or(Some(value.span)),
                    },
                )?;
                let mut exits = value.exits.clone();
                if exits.remove(&Exit::Local) {
                    exits.insert(Exit::Yield(target));
                }
                (Statement::Yield(value, target), exits)
            }
            ast::Statement::Perform(syntax) => {
                let value = self.performed(syntax, ctx)?;
                let exits = value.exits.clone();
                (Statement::Perform(value), exits)
            }
            ast::Statement::Match(value) => {
                let value = self.expr(value, ctx, Some(Ty::Unit))?;
                let exits = value.exits.clone();
                (Statement::Perform(value), exits)
            }
            ast::Statement::LoopExit { kind, value, span } => {
                let (target, ty, exit) = match kind {
                    ast::LoopExit::Next | ast::LoopExit::Finish => {
                        let (id, state, result) = ctx.repeats.last().cloned().ok_or_else(|| {
                            control_diagnostics::exit_target(
                                self.presentation_context(),
                                if *kind == ast::LoopExit::Next {
                                    "next"
                                } else {
                                    "finish"
                                },
                                "repeat",
                                *span,
                                ctx,
                            )
                        })?;
                        if *kind == ast::LoopExit::Next {
                            (id, Some(state), Exit::Next(id))
                        } else {
                            (id, Some(result), Exit::Finish(id))
                        }
                    }
                    ast::LoopExit::Skip | ast::LoopExit::Stop => {
                        let id = *ctx.fors.last().ok_or_else(|| {
                            control_diagnostics::exit_target(
                                self.presentation_context(),
                                if *kind == ast::LoopExit::Skip {
                                    "skip"
                                } else {
                                    "stop"
                                },
                                "for each",
                                *span,
                                ctx,
                            )
                        })?;
                        (
                            id,
                            None,
                            if *kind == ast::LoopExit::Skip {
                                Exit::Skip(id)
                            } else {
                                Exit::Stop(id)
                            },
                        )
                    }
                };
                let value = value
                    .as_ref()
                    .map(|e| {
                        if let Some(ty) = ty {
                            self.expr_expected(
                                e,
                                ctx,
                                diagnostics::Expectation {
                                    ty,
                                    reason: diagnostics::ExpectationReason::Control(
                                        match kind {
                                            ast::LoopExit::Next => "next",
                                            ast::LoopExit::Finish => "finish",
                                            ast::LoopExit::Skip => "skip",
                                            ast::LoopExit::Stop => "stop",
                                        }
                                        .into(),
                                    ),
                                    origin: ctx
                                        .control_origins
                                        .get(&target)
                                        .and_then(|o| {
                                            if *kind == ast::LoopExit::Next {
                                                o.state
                                            } else {
                                                o.result
                                            }
                                        })
                                        .or(Some(e.span)),
                                },
                            )
                        } else {
                            self.expr(e, ctx, None)
                        }
                    })
                    .transpose()?;
                let mut exits = value.as_ref().map_or_else(local, |e| e.exits.clone());
                if exits.remove(&Exit::Local) {
                    exits.insert(exit);
                }
                (
                    Statement::Exit {
                        kind: *kind,
                        target,
                        value,
                        span: *span,
                    },
                    exits,
                )
            }
            _ => {
                return Err(crate::failures::internal(
                    crate::failures::Check::InternalControlFormReachedSourceChecking,
                    "R068",
                    statement.span(),
                ));
            }
        })
    }

    #[inline(never)]
    fn prepare_for_each(
        &mut self,
        loop_: &ast::ForEach,
        ctx: &mut Context,
    ) -> Result<PreparedForEach, Diagnostic> {
        let element = self.solver.fresh(loop_.span)?;
        let input = self.expr(&loop_.input, ctx, Some(Ty::list(element.clone())))?;
        let target = self.target();
        let mut inner = ctx.clone();
        inner.depth += 1;
        inner.locals.clear();
        inner.yield_target = None;
        inner.fors.push(target);
        let item = self.binding(&loop_.item.0, element, loop_.item.1);
        inner.locals.insert(item.name.clone());
        inner.insert_binding(item.name.clone(), item.clone());
        let index = if let Some((name, span, position)) = &loop_.index {
            if !inner.locals.insert(name.clone()) {
                return Err(type_diagnostics::duplicate(
                    self.presentation_context(),
                    name,
                    "loop binding",
                    *span,
                    Some(item.span),
                    "E_SCOPE",
                    "R017",
                ));
            }
            let binding = self.binding(
                name,
                Ty::named(if *position { "Position" } else { "Index" }, vec![]),
                *span,
            );
            inner.insert_binding(name.clone(), binding.clone());
            Some((binding, *position))
        } else {
            None
        };
        Ok(PreparedForEach {
            input,
            target,
            inner,
            item,
            index,
        })
    }

    fn for_each_statement(
        &mut self,
        loop_: &ast::ForEach,
        ctx: &mut Context,
    ) -> Result<(Statement, BTreeSet<Exit>), Diagnostic> {
        let PreparedForEach {
            input,
            target,
            mut inner,
            item,
            index,
        } = self.prepare_for_each(loop_, ctx)?;
        let (body, mut exits) = self.statements(&loop_.statements, &mut inner)?;
        exits.remove(&Exit::Skip(target));
        exits.remove(&Exit::Stop(target));
        exits.insert(Exit::Local);
        exits = sequence(&input.exits, &exits);
        ctx.used.extend(inner.used);
        Ok((
            Statement::ForEach {
                item,
                index,
                input,
                body,
                target,
                span: loop_.span,
            },
            exits,
        ))
    }
}

impl Checker<'_> {
    /// The value a `perform` runs. Kept out of the statement checker, which every nested block
    /// passes through, so that the diagnostic it may build costs stack only here.
    #[inline(never)]
    fn performed(&mut self, syntax: &ast::Expr, ctx: &mut Context) -> Result<Expr, Diagnostic> {
        match self.expr(syntax, ctx, Some(Ty::Unit)) {
            Err(mut diagnostic) if diagnostic.code == "E_TYPE" => {
                self.unused_result(syntax, ctx, &mut diagnostic);
                Err(diagnostic)
            }
            result => result,
        }
    }

    /// A `perform` that receives an Outcome, an Option or an Assessment says what the call can
    /// do and what the writer can write: pass a failure on with `?` when the function's result
    /// can carry it, or decide what happens with `when`.
    fn unused_result(&mut self, syntax: &ast::Expr, ctx: &Context, diagnostic: &mut Diagnostic) {
        let mut probe = ctx.clone();
        let Ok(found) = self.transaction(|c| {
            let value = c.expr(syntax, &mut probe, None)?;
            c.solver.resolve_checked(&value.ty, value.span)
        }) else {
            return;
        };
        let Ty::Named(carrier, arguments) = &found else {
            return;
        };
        let (written, call) = match &syntax.kind {
            ast::ExprKind::Call {
                name, name_span, ..
            } => {
                // The name as the writer spelled it, with their alias, not as linking qualified it.
                let spelled = self.written_at(**name_span);
                let name = if spelled.is_empty() { name } else { &spelled };
                let shown = name.rsplit('.').next().unwrap_or(name).to_owned();
                (format!("`{shown}`"), format!("call {name}(…)"))
            }
            _ => ("This expression".to_owned(), "…".to_owned()),
        };
        let (headline, help) = match carrier.as_str() {
            "Outcome" if arguments.len() == 2 => {
                let reason = &arguments[1];
                let result = self.solver.resolve_checked(&ctx.result, syntax.span).ok();
                let pass = match &result {
                    Some(Ty::Named(name, outer)) if name == "Outcome" && outer.len() == 2 => {
                        if outer[1] == *reason {
                            Some(format!("Write `perform ({call})?` to pass the failure on"))
                        } else {
                            self.source_cases(&outer[1], syntax.span).ok().and_then(|cases| {
                                cases.into_iter().find(|(_, payload)| payload.as_ref() == Some(reason)).map(
                                    |(case, _)| {
                                        format!(
                                            "Write `perform ({call})? because {case}` to pass the failure on as `{case}`"
                                        )
                                    },
                                )
                            })
                        }
                    }
                    _ => None,
                };
                let decide = "decide what happens with `when … is imperfect with …`";
                (
                    format!("{written} can fail, so its result has to be used."),
                    match pass {
                        Some(pass) => format!("{pass}, or {decide}."),
                        None => "Decide what happens with `when … is perfect with value then … is imperfect with issue then …`.".to_owned(),
                    },
                )
            }
            "Option" => (
                format!("{written} can find nothing, so its result has to be used."),
                "Decide what happens with `when … is present with value then … is absent then …`."
                    .to_owned(),
            ),
            "Assessment" => (
                format!("{written} can report concerns, so its result has to be used."),
                "Read its concerns with `….concerns`, or keep the assessment with `let`."
                    .to_owned(),
            ),
            _ => return,
        };
        diagnostic.message = headline.into_boxed_str();
        diagnostic.notes = vec![help];
    }
}
