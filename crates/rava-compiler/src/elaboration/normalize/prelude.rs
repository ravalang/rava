//! Monomorphic prelude bodies with explicit values, loops and outcomes.
use super::*;
pub(super) fn next(value: ast::Expr, span: Span) -> ast::Statement {
    ast::Statement::LoopExit {
        kind: ast::LoopExit::Next,
        value: Some(value),
        span,
    }
}
pub(super) fn finish(value: ast::Expr, span: Span) -> ast::Statement {
    ast::Statement::LoopExit {
        kind: ast::LoopExit::Finish,
        value: Some(value),
        span,
    }
}
pub(super) fn repeat(initial: ast::Expr, body: Vec<ast::Statement>, span: Span) -> ast::Expr {
    ast::Expr::new(
        ast::ExprKind::Repeat(Box::new(ast::RepeatExpr {
            state: "_state".into(),
            state_span: span,
            initial: Box::new(initial),
            statements: body,
        })),
        span,
    )
}
pub(super) fn bool_match(
    condition: ast::Expr,
    yes: Vec<ast::Statement>,
    no: Vec<ast::Statement>,
    span: Span,
) -> ast::Expr {
    match_expr(
        condition,
        vec![
            ast::MatchArm {
                pattern: ast::Pattern {
                    kind: ast::PatternKind::Literal(bool_expr(true, span)),
                    span,
                },
                guard: None,
                statements: yes,
                span,
            },
            ast::MatchArm {
                pattern: ast::Pattern {
                    kind: ast::PatternKind::Literal(bool_expr(false, span)),
                    span,
                },
                guard: None,
                statements: no,
                span,
            },
        ],
        span,
    )
}
impl Normalizer<'_, '_> {
    pub(super) fn helper(
        &mut self,
        operation: &str,
        signature: &Ty,
        span: Span,
    ) -> Result<String, Diagnostic> {
        if ["as number", "concatenate"].contains(&operation) {
            return Ok(operation.into());
        }
        let key = (operation.to_owned(), signature.clone());
        if let Some(name) = self.helper_names.get(&key) {
            return Ok(name.clone());
        }
        if self.specialization_count() >= MAX_SPECIALIZATIONS {
            return Err(type_diagnostics::limit(
                "specialized functions",
                MAX_SPECIALIZATIONS,
                self.specialization_count() + 1,
                "R014",
                span,
            ));
        }
        let helper = self.fresh("_rava_prelude");
        self.helper_names.insert(key, helper.clone());
        let (parameters, result, effects) = self.normalized_signature(signature, span)?;
        let Ty::Function(types, output, _) = signature else {
            return Err(crate::failures::internal(
                crate::failures::Check::PreludeFunctionSignatureExpected,
                "R016",
                span,
            ));
        };
        let value = |i: usize| name(format!("_arg{i}"), span);
        let body = if let Some(body) = self.narrative_helper(operation, signature, span)? {
            body
        } else {
            match operation {
                "_divide" => {
                    let zero = if types[0].1 == Ty::Int {
                        integer(0, span)
                    } else {
                        ast::Expr::new(ast::ExprKind::Number("0.0".into()), span)
                    };
                    let reason =
                        self.constructed(&Ty::named("ArithmeticIssue", vec![]), 0, None, span)?;
                    let failed = self.constructed(output, 1, Some(reason), span)?;
                    let quotient = ast::Expr::new(
                        ast::ExprKind::Intrinsic(Box::new(ast::IntrinsicExpr {
                            operation: ast::Intrinsic::Divide,
                            arguments: vec![value(0), value(1)],
                            result: ast::Type::Number,
                        })),
                        span,
                    );
                    let success = self.constructed(output, 0, Some(quotient), span)?;
                    vec![return_stmt(conditional(
                        binary(ast::Binary::Equal, value(1), zero, span),
                        failed,
                        success,
                        span,
                    ))]
                }
                "as natural" => {
                    let reason =
                        self.constructed(&Ty::named("RangeIssue", vec![]), 0, None, span)?;
                    let failed = self.constructed(output, 1, Some(reason), span)?;
                    let nat = self.wrap(&Ty::named("Nat", vec![]), value(0), span)?;
                    let success = self.constructed(output, 0, Some(nat), span)?;
                    vec![return_stmt(conditional(
                        binary(ast::Binary::Less, value(0), integer(0, span), span),
                        failed,
                        success,
                        span,
                    ))]
                }
                "index" => vec![return_stmt(self.wrap(output, value(0), span)?)],
                "as integer" => vec![return_stmt(self.opaque_integer(
                    &types[0].1,
                    value(0),
                    span,
                ))],
                "_nat_add" | "_nat_multiply" => {
                    let raw = binary(
                        if operation == "_nat_add" {
                            ast::Binary::Add
                        } else {
                            ast::Binary::Multiply
                        },
                        self.opaque_integer(&types[0].1, value(0), span),
                        self.opaque_integer(&types[1].1, value(1), span),
                        span,
                    );
                    vec![return_stmt(self.wrap(output, raw, span)?)]
                }
                "position" => {
                    let reason =
                        self.constructed(&Ty::named("RangeIssue", vec![]), 1, None, span)?;
                    let failed = self.constructed(output, 1, Some(reason), span)?;
                    let position = self.wrap(&Ty::named("Position", vec![]), value(0), span)?;
                    let success = self.constructed(output, 0, Some(position), span)?;
                    vec![return_stmt(conditional(
                        binary(
                            ast::Binary::Equal,
                            field(value(0), "value", span),
                            integer(0, span),
                            span,
                        ),
                        failed,
                        success,
                        span,
                    ))]
                }
                "as index" | "as position" => {
                    let raw = self.opaque_integer(&types[0].1, value(0), span);
                    let raw = binary(
                        if operation == "as index" {
                            ast::Binary::Subtract
                        } else {
                            ast::Binary::Add
                        },
                        raw,
                        integer(1, span),
                        span,
                    );
                    let nat = self.wrap(&Ty::named("Nat", vec![]), raw, span)?;
                    vec![return_stmt(self.wrap(output, nat, span)?)]
                }
                "size" | "total" | "average" => self.fold_body(operation, signature, span)?,
                "minimum" | "maximum" => self.extremum_body(operation, signature, span)?,
                "_extract_first" => {
                    let list = &types[0].1;
                    let (owner, empty) = self.case_name(list, 0, span)?;
                    let (_, cons) = self.case_name(list, 1, span)?;
                    let absent = self.constructed(output, 1, None, span)?;
                    let present = self.constructed(
                        output,
                        0,
                        Some(field(name("_link", span), "left", span)),
                        span,
                    )?;
                    vec![return_stmt(match_expr(
                        value(0),
                        vec![
                            case_arm(&owner, &empty, None, vec![return_stmt(absent)], span),
                            case_arm(
                                &owner,
                                &cons,
                                Some("_link".into()),
                                vec![return_stmt(present)],
                                span,
                            ),
                        ],
                        span,
                    ))]
                }
                "_extract_index" => {
                    let list = &types[1].1;
                    let raw = self.opaque_integer(&types[0].1, value(0), span);
                    let initial = self.pair_value(list, &Ty::Int, value(1), raw, span)?;
                    let (owner, empty) = self.case_name(list, 0, span)?;
                    let (_, cons) = self.case_name(list, 1, span)?;
                    let absent = self.constructed(output, 1, None, span)?;
                    let present = self.constructed(
                        output,
                        0,
                        Some(field(name("_link", span), "left", span)),
                        span,
                    )?;
                    let remaining = field(name("_state", span), "right", span);
                    let advance = self.pair_value(
                        list,
                        &Ty::Int,
                        field(name("_link", span), "right", span),
                        binary(
                            ast::Binary::Subtract,
                            remaining.clone(),
                            integer(1, span),
                            span,
                        ),
                        span,
                    )?;
                    let chosen = bool_match(
                        binary(ast::Binary::Equal, remaining, integer(0, span), span),
                        vec![finish(present, span)],
                        vec![next(advance, span)],
                        span,
                    );
                    let matched = match_expr(
                        field(name("_state", span), "left", span),
                        vec![
                            case_arm(&owner, &empty, None, vec![finish(absent, span)], span),
                            case_arm(
                                &owner,
                                &cons,
                                Some("_link".into()),
                                vec![ast::Statement::Match(chosen)],
                                span,
                            ),
                        ],
                        span,
                    );
                    vec![return_stmt(repeat(
                        initial,
                        vec![ast::Statement::Match(matched)],
                        span,
                    ))]
                }
                "_reverse" => {
                    let list = &types[0].1;
                    let Ty::Named(_, args) = list else {
                        return Err(crate::failures::internal(
                            crate::failures::Check::ListTypeExpected,
                            "R014",
                            span,
                        ));
                    };
                    let (owner, empty) = self.case_name(list, 0, span)?;
                    let (_, cons) = self.case_name(list, 1, span)?;
                    let initial = self.pair_value(list, list, value(0), value(1), span)?;
                    let head = field(name("_link", span), "left", span);
                    let tail = field(name("_link", span), "right", span);
                    let accumulated = field(name("_state", span), "right", span);
                    let link = self.pair_value(&args[0], list, head, accumulated.clone(), span)?;
                    let pushed = self.constructed(list, 1, Some(link), span)?;
                    let advance = self.pair_value(list, list, tail, pushed, span)?;
                    let matched = match_expr(
                        field(name("_state", span), "left", span),
                        vec![
                            case_arm(&owner, &empty, None, vec![finish(accumulated, span)], span),
                            case_arm(
                                &owner,
                                &cons,
                                Some("_link".into()),
                                vec![next(advance, span)],
                                span,
                            ),
                        ],
                        span,
                    );
                    vec![return_stmt(repeat(
                        initial,
                        vec![ast::Statement::Match(matched)],
                        span,
                    ))]
                }
                "append" | "concatenate lists" => {
                    let list = output.as_ref();
                    let Ty::Named(_, args) = list else {
                        return Err(crate::failures::internal(
                            crate::failures::Check::ListTypeExpected,
                            "R014",
                            span,
                        ));
                    };
                    let reverse_sig = Ty::Function(
                        vec![
                            ("input".into(), list.clone()),
                            ("onto".into(), list.clone()),
                        ],
                        Box::new(list.clone()),
                        0,
                    );
                    let reverse = self.helper("_reverse", &reverse_sig, span)?;
                    let empty = self.constructed(list, 0, None, span)?;
                    let left = if operation == "append" {
                        value(1)
                    } else {
                        value(0)
                    };
                    let initial = call(
                        &reverse,
                        vec![("input".into(), left), ("onto".into(), empty.clone())],
                        span,
                    );
                    let right = if operation == "append" {
                        let link = self.pair_value(&args[0], list, value(0), empty, span)?;
                        self.constructed(list, 1, Some(link), span)?
                    } else {
                        value(1)
                    };
                    vec![
                        let_stmt("_reversed", initial, span),
                        return_stmt(call(
                            &reverse,
                            vec![
                                ("input".into(), name("_reversed", span)),
                                ("onto".into(), right),
                            ],
                            span,
                        )),
                    ]
                }
                "run tasks" | "run until imperfect" => {
                    let Ty::Named(_, elements) = &types[0].1 else {
                        return Err(crate::failures::internal(
                            crate::failures::Check::TaskListExpected,
                            "R058",
                            span,
                        ));
                    };
                    let dispatcher = self.dispatch_name(&elements[0], span)?;
                    let result = self.syntax_type(output, span)?;
                    let expression = ast::Expr::new(
                        ast::ExprKind::Intrinsic(Box::new(ast::IntrinsicExpr {
                            operation: ast::Intrinsic::Tasks {
                                dispatcher,
                                until_imperfect: operation == "run until imperfect",
                            },
                            arguments: vec![value(0), value(1), value(2)],
                            result,
                        })),
                        span,
                    );
                    vec![return_stmt(expression)]
                }
                "process until imperfect" => self.until_body(signature, span)?,
                "map outcomes" | "process sequentially" | "_coerce_function_list" => {
                    self.map_body(signature, span)?
                }
                _ => {
                    return Err(crate::failures::lowered(
                        crate::failures::Check::NativePreludeOperation,
                        "E_CORE",
                        "R016",
                        format!("missing native prelude operation {operation}"),
                        span,
                    ));
                }
            }
        };
        let mut kind = super::super::source_origins::LoweringKind::Prelude {
            operation: operation.into(),
        };
        let mut targets = lowering::targets(&body)?;
        if let Some((mode, rule)) = operation.split_once(':')
            && matches!(mode, "_rule_must" | "_rule_should")
        {
            let info = &self.checker.rules[rule];
            let origin = &self.checker.standard_intrinsics.symbols
                [&(rava_source::identity::SymbolKind::Rule, rule.into())];
            let callback = &types[1].1;
            let dispatch = &self.dispatches[callback];
            let site_key = format!("function:{}:{:?}", info.function, Vec::<Ty>::new());
            let case = dispatch.keys[&site_key] + 1;
            kind = super::super::source_origins::LoweringKind::RuleCheck {
                rule: origin.key.clone(),
                fingerprint: info.fingerprint.clone(),
                case,
                label: self
                    .checker
                    .module
                    .domain
                    .as_ref()
                    .map_or_else(|| rule.to_owned(), |domain| format!("{domain}.{rule}")),
                must: mode == "_rule_must",
            };
            // The dispatcher is a checked relationship, rather than a called function.
            targets.push(dispatch.name.clone());
        }
        self.function_origins.insert(
            helper.clone(),
            super::super::source_origins::NormalizedOrigin::Generated(
                super::super::source_origins::LoweringRecipe {
                    kind,
                    types: parameters
                        .iter()
                        .map(|(_, _, ty)| ty.clone())
                        .chain([result.clone()])
                        .collect(),
                    targets,
                },
            ),
        );
        self.output.functions.push(function(
            helper.clone(),
            parameters,
            result,
            effects,
            body,
            span,
        ));
        Ok(helper)
    }
    pub(super) fn wrap(
        &mut self,
        ty: &Ty,
        value: ast::Expr,
        span: Span,
    ) -> Result<ast::Expr, Diagnostic> {
        let owner = self.type_name(ty, span)?;
        Ok(record(&owner, vec![("value".into(), value)], span))
    }
    fn fold_body(
        &mut self,
        operation: &str,
        signature: &Ty,
        span: Span,
    ) -> Result<Vec<ast::Statement>, Diagnostic> {
        let Ty::Function(params, output, _) = signature else {
            return Err(crate::failures::internal(
                crate::failures::Check::FoldSignatureExpected,
                "R016",
                span,
            ));
        };
        let list = &params[0].1;
        let Ty::Named(_, args) = list else {
            return Err(crate::failures::internal(
                crate::failures::Check::FoldListTypeExpected,
                "R014",
                span,
            ));
        };
        let element = &args[0];
        let sum_type = if operation == "size" {
            Ty::Int
        } else if operation == "average" {
            Ty::Number
        } else {
            element.clone()
        };
        let zero = if sum_type == Ty::Number {
            ast::Expr::new(ast::ExprKind::Number("0.0".into()), span)
        } else {
            integer(0, span)
        };
        let accumulator = if operation == "average" {
            Ty::pair(Ty::Number, Ty::Int)
        } else {
            sum_type.clone()
        };
        let zero = if operation == "average" {
            self.pair_value(&Ty::Number, &Ty::Int, zero, integer(0, span), span)?
        } else {
            zero
        };
        let initial = self.pair_value(list, &accumulator, name("_arg0", span), zero, span)?;
        let accumulated = field(name("_state", span), "right", span);
        let head = field(name("_link", span), "left", span);
        let tail = field(name("_link", span), "right", span);
        let next_accumulator = match operation {
            "size" => binary(
                ast::Binary::Add,
                accumulated.clone(),
                integer(1, span),
                span,
            ),
            "total" => binary(ast::Binary::Add, accumulated.clone(), head, span),
            _ => {
                let head = if element == &Ty::Int {
                    call("as number", vec![("value".into(), head)], span)
                } else {
                    head
                };
                let total = binary(
                    ast::Binary::Add,
                    field(accumulated.clone(), "left", span),
                    head,
                    span,
                );
                let count = binary(
                    ast::Binary::Add,
                    field(accumulated.clone(), "right", span),
                    integer(1, span),
                    span,
                );
                self.pair_value(&Ty::Number, &Ty::Int, total, count, span)?
            }
        };
        let completed = match operation {
            "size" => self.wrap(output, accumulated.clone(), span)?,
            "total" => accumulated.clone(),
            _ => {
                let count = field(accumulated.clone(), "right", span);
                let denominator = call("as number", vec![("value".into(), count.clone())], span);
                let quotient = ast::Expr::new(
                    ast::ExprKind::Intrinsic(Box::new(ast::IntrinsicExpr {
                        operation: ast::Intrinsic::Divide,
                        arguments: vec![field(accumulated.clone(), "left", span), denominator],
                        result: ast::Type::Number,
                    })),
                    span,
                );
                let present = self.constructed(output, 0, Some(quotient), span)?;
                let absent = self.constructed(output, 1, None, span)?;
                conditional(
                    binary(ast::Binary::Equal, count, integer(0, span), span),
                    absent,
                    present,
                    span,
                )
            }
        };
        let advance = self.pair_value(list, &accumulator, tail, next_accumulator, span)?;
        let (owner, empty) = self.case_name(list, 0, span)?;
        let (_, cons) = self.case_name(list, 1, span)?;
        let matched = match_expr(
            field(name("_state", span), "left", span),
            vec![
                case_arm(&owner, &empty, None, vec![finish(completed, span)], span),
                case_arm(
                    &owner,
                    &cons,
                    Some("_link".into()),
                    vec![next(advance, span)],
                    span,
                ),
            ],
            span,
        );
        Ok(vec![return_stmt(repeat(
            initial,
            vec![ast::Statement::Match(matched)],
            span,
        ))])
    }
    fn extremum_body(
        &mut self,
        operation: &str,
        signature: &Ty,
        span: Span,
    ) -> Result<Vec<ast::Statement>, Diagnostic> {
        let Ty::Function(params, output, _) = signature else {
            return Err(crate::failures::internal(
                crate::failures::Check::ExtremumSignatureExpected,
                "R016",
                span,
            ));
        };
        let list = &params[0].1;
        let Ty::Named(_, args) = list else {
            return Err(crate::failures::internal(
                crate::failures::Check::ExtremumListTypeExpected,
                "R014",
                span,
            ));
        };
        let element = &args[0];
        let (owner, empty) = self.case_name(list, 0, span)?;
        let (_, cons) = self.case_name(list, 1, span)?;
        let absent = self.constructed(output, 1, None, span)?;
        let initial = self.pair_value(
            list,
            element,
            field(name("_first", span), "right", span),
            field(name("_first", span), "left", span),
            span,
        )?;
        let head = field(name("_link", span), "left", span);
        let best = field(name("_state", span), "right", span);
        let (left, right) = if matches!(element,Ty::Named(name,_) if ["Nat","Index","Position","Instant","Duration"].contains(&name.as_str()))
        {
            (
                self.opaque_integer(element, head.clone(), span),
                self.opaque_integer(element, best.clone(), span),
            )
        } else {
            (head.clone(), best.clone())
        };
        let selection = conditional(
            binary(
                if operation == "minimum" {
                    ast::Binary::Less
                } else {
                    ast::Binary::Greater
                },
                left,
                right,
                span,
            ),
            head,
            best.clone(),
            span,
        );
        let advance = self.pair_value(
            list,
            element,
            field(name("_link", span), "right", span),
            selection,
            span,
        )?;
        let present = self.constructed(output, 0, Some(best), span)?;
        let scan = match_expr(
            field(name("_state", span), "left", span),
            vec![
                case_arm(&owner, &empty, None, vec![finish(present, span)], span),
                case_arm(
                    &owner,
                    &cons,
                    Some("_link".into()),
                    vec![next(advance, span)],
                    span,
                ),
            ],
            span,
        );
        let body = match_expr(
            name("_arg0", span),
            vec![
                case_arm(&owner, &empty, None, vec![return_stmt(absent)], span),
                case_arm(
                    &owner,
                    &cons,
                    Some("_first".into()),
                    vec![return_stmt(repeat(
                        initial,
                        vec![ast::Statement::Match(scan)],
                        span,
                    ))],
                    span,
                ),
            ],
            span,
        );
        Ok(vec![return_stmt(body)])
    }
    fn map_body(&mut self, signature: &Ty, span: Span) -> Result<Vec<ast::Statement>, Diagnostic> {
        let Ty::Function(params, output, _) = signature else {
            return Err(crate::failures::internal(
                crate::failures::Check::MapSignatureExpected,
                "R016",
                span,
            ));
        };
        let list = &params[0].1;
        let callback = params.get(1).map(|p| &p.1);
        let result_list = output.as_ref();
        let Ty::Named(_, result_args) = result_list else {
            return Err(crate::failures::internal(
                crate::failures::Check::MappedListExpected,
                "R014",
                span,
            ));
        };
        let result_item = &result_args[0];
        let dispatch = callback.map(|c| self.dispatch_name(c, span)).transpose()?;
        let empty_result = self.constructed(result_list, 0, None, span)?;
        let initial =
            self.pair_value(list, result_list, name("_arg0", span), empty_result, span)?;
        let called = if let Some(callback) = callback {
            call(
                dispatch.as_ref().expect("callback dispatcher"),
                vec![
                    (callee_label(callback), name("_arg1", span)),
                    ("item".into(), field(name("_link", span), "left", span)),
                ],
                span,
            )
        } else {
            let Ty::Named(_, items) = list else {
                return Err(crate::failures::internal(
                    crate::failures::Check::CallableListExpected,
                    "R058",
                    span,
                ));
            };
            let source = items[0].clone();
            self.add_site(
                result_item,
                format!("adapter:{source:?}"),
                SiteTarget::Adapter(source.clone()),
                vec![(source, field(name("_link", span), "left", span))],
                span,
            )?
        };
        let accumulated = field(name("_state", span), "right", span);
        let linked = self.pair_value(
            result_item,
            result_list,
            name("_mapped", span),
            accumulated.clone(),
            span,
        )?;
        let pushed = self.constructed(result_list, 1, Some(linked), span)?;
        let advance = self.pair_value(
            list,
            result_list,
            field(name("_link", span), "right", span),
            pushed,
            span,
        )?;
        let reverse_sig = Ty::Function(
            vec![
                ("input".into(), result_list.clone()),
                ("onto".into(), result_list.clone()),
            ],
            Box::new(result_list.clone()),
            0,
        );
        let reverse = self.helper("_reverse", &reverse_sig, span)?;
        let empty = self.constructed(result_list, 0, None, span)?;
        let completed = call(
            &reverse,
            vec![("input".into(), accumulated), ("onto".into(), empty)],
            span,
        );
        let (owner, empty) = self.case_name(list, 0, span)?;
        let (_, cons) = self.case_name(list, 1, span)?;
        let matched = match_expr(
            field(name("_state", span), "left", span),
            vec![
                case_arm(&owner, &empty, None, vec![finish(completed, span)], span),
                case_arm(
                    &owner,
                    &cons,
                    Some("_link".into()),
                    vec![let_stmt("_mapped", called, span), next(advance, span)],
                    span,
                ),
            ],
            span,
        );
        Ok(vec![return_stmt(repeat(
            initial,
            vec![ast::Statement::Match(matched)],
            span,
        ))])
    }
}
