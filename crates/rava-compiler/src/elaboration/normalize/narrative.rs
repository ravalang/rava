//! Lower narrative callbacks to typed loops and bounded native collection kernels.
use super::prelude::{bool_match, finish, next, repeat};
use super::*;
fn repeat_as(state: &str, initial: ast::Expr, body: Vec<ast::Statement>, span: Span) -> ast::Expr {
    ast::Expr::new(
        ast::ExprKind::Repeat(Box::new(ast::RepeatExpr {
            state: state.into(),
            state_span: span,
            initial: Box::new(initial),
            statements: body,
        })),
        span,
    )
}
fn text(value: &str, span: Span) -> ast::Expr {
    ast::Expr::new(ast::ExprKind::String(value.into()), span)
}
impl Normalizer<'_, '_> {
    pub(super) fn narrative_helper(
        &mut self,
        operation: &str,
        signature: &Ty,
        span: Span,
    ) -> Result<Option<Vec<ast::Statement>>, Diagnostic> {
        let Ty::Function(parameters, output, _) = signature else {
            return Err(crate::failures::internal(
                crate::failures::Check::HelperRequiresFunctionType,
                "R016",
                span,
            ));
        };
        let arg = |i| name(format!("_arg{i}"), span);
        let code = if let Some(code) = operation.strip_prefix("_collection_") {
            Some(code.parse::<u32>().map_err(|_| {
                crate::failures::internal(
                    crate::failures::Check::InvalidCollectionOperation,
                    "R040",
                    span,
                )
            })?)
        } else {
            match operation {
                "_literal_text" => Some(69),
                "unique values" => Some(1),
                "checked dictionary" => Some(3),
                "combined sets" => Some(4),
                "shared values" => Some(5),
                "excluding values" => Some(6),
                "contains" => Some(7),
                "size" => Some(8),
                "finite decimal" => Some(18),
                "parse json" => Some(66),
                "render json" => Some(67),
                "render canonical json" => Some(68),
                "compile selector" => Some(19),
                "select nodes" => Some(20),
                "select one" => Some(21),
                "replace one" => Some(22),
                "ordered values" => Some(10),
                "ordered entries" => Some(11),
                _ => rava_core::resources::operation(operation).map(|o| o.code),
            }
        };
        if let Some(code) = code {
            let result = self.syntax_type(output, span)?;
            let intrinsic = ast::Expr::new(
                ast::ExprKind::Intrinsic(Box::new(ast::IntrinsicExpr {
                    operation: ast::Intrinsic::Collection(code),
                    arguments: (0..parameters.len()).map(arg).collect(),
                    result,
                })),
                span,
            );
            return Ok(Some(vec![return_stmt(intrinsic)]));
        }
        Ok(Some(if operation == "_nat_literal" {
            let owner = self.type_name(output, span)?;
            let field = "value";
            vec![return_stmt(record(
                &owner,
                vec![(field.into(), arg(0))],
                span,
            ))]
        } else if operation == "_json_decimal" {
            let checked = Ty::outcome((**output).clone(), Ty::named("JsonIssue", vec![]));
            let result = self.syntax_type(&checked, span)?;
            let value = ast::Expr::new(
                ast::ExprKind::Intrinsic(Box::new(ast::IntrinsicExpr {
                    operation: ast::Intrinsic::Collection(18),
                    arguments: vec![arg(0)],
                    result,
                })),
                span,
            );
            let (owner, perfect) = self.case_name(&checked, 0, span)?;
            let (_, imperfect) = self.case_name(&checked, 1, span)?;
            vec![return_stmt(match_expr(
                value,
                vec![
                    case_arm(
                        &owner,
                        &perfect,
                        Some("_decimal".into()),
                        vec![return_stmt(name("_decimal", span))],
                        span,
                    ),
                    case_arm(
                        &owner,
                        &imperfect,
                        Some("_json_issue".into()),
                        vec![ast::Statement::CoreTrap(span)],
                        span,
                    ),
                ],
                span,
            ))]
        } else if operation == "decode node" {
            let Ty::Named(_, args) = &parameters[0].1 else {
                unreachable!()
            };
            let callback = Ty::Function(
                vec![("node".into(), Ty::named("DataNode", vec![]))],
                Box::new(Ty::outcome(
                    args[0].clone(),
                    Ty::named("SchemaIssue", vec![]),
                )),
                0,
            );
            let dispatch = self.dispatch_name(&callback, span)?;
            vec![return_stmt(call(
                &dispatch,
                vec![
                    (callee_label(&callback), field(arg(0), "decode", span)),
                    ("node".into(), arg(1)),
                ],
                span,
            ))]
        } else if operation == "validate tree" {
            let issue = Ty::named("SchemaIssue", vec![]);
            let checked = Ty::outcome(Ty::Unit, issue.clone());
            let callback = Ty::Function(
                vec![("tree".into(), Ty::named("DataTree", vec![]))],
                Box::new(checked.clone()),
                0,
            );
            let dispatch = self.dispatch_name(&callback, span)?;
            let result = call(
                &dispatch,
                vec![
                    (callee_label(&callback), field(arg(1), "check", span)),
                    ("tree".into(), arg(0)),
                ],
                span,
            );
            let validated = Ty::named("ValidatedTree", vec![]);
            let owner = self.type_name(&validated, span)?;
            let certificate = record(
                &owner,
                vec![
                    ("value".into(), arg(0)),
                    ("schema_name".into(), field(arg(1), "name", span)),
                    ("schema_version".into(), field(arg(1), "version", span)),
                ],
                span,
            );
            let yes = self.constructed(output, 0, Some(certificate), span)?;
            let no = self.constructed(output, 1, Some(name("_schema_issue", span)), span)?;
            let (owner, perfect) = self.case_name(&checked, 0, span)?;
            let (_, imperfect) = self.case_name(&checked, 1, span)?;
            vec![return_stmt(match_expr(
                result,
                vec![
                    case_arm(
                        &owner,
                        &perfect,
                        Some("_unit".into()),
                        vec![return_stmt(yes)],
                        span,
                    ),
                    case_arm(
                        &owner,
                        &imperfect,
                        Some("_schema_issue".into()),
                        vec![return_stmt(no)],
                        span,
                    ),
                ],
                span,
            ))]
        } else if operation.starts_with("_query_") {
            match operation {
                "_query_join" | "_query_left_join" => self.join_body(operation, signature, span)?,
                _ => self.query_map_body(operation, signature, span)?,
            }
        } else if let Some(mode) = operation.strip_prefix("_quant_") {
            self.quantifier_body(mode, signature, span)?
        } else if operation.starts_with("_rule_") {
            self.rule_body(operation, signature, span)?
        } else if operation == "combine assessments" {
            let Ty::Named(_, outcome_args) = output.as_ref() else {
                return Err(crate::failures::internal(
                    crate::failures::Check::AssessmentResultType,
                    "R032",
                    span,
                ));
            };
            let assessment = &outcome_args[0];
            let concerns = Ty::list(Ty::named("Concern", vec![]));
            let concat_ty = Ty::Function(
                vec![
                    ("left".into(), concerns.clone()),
                    ("right".into(), concerns.clone()),
                ],
                Box::new(concerns),
                0,
            );
            let concat = self.helper("concatenate lists", &concat_ty, span)?;
            let reports = call(
                &concat,
                vec![
                    ("left".into(), field(arg(0), "concerns", span)),
                    ("right".into(), field(arg(1), "concerns", span)),
                ],
                span,
            );
            let owner = self.type_name(assessment, span)?;
            let merged = record(
                &owner,
                vec![
                    ("value".into(), field(arg(0), "value", span)),
                    ("concerns".into(), reports),
                ],
                span,
            );
            let success = self.constructed(output, 0, Some(merged), span)?;
            let issue = self.constructed(&outcome_args[1], 0, None, span)?;
            let failure = self.constructed(output, 1, Some(issue), span)?;
            vec![return_stmt(conditional(
                binary(
                    ast::Binary::Equal,
                    field(arg(0), "value", span),
                    field(arg(1), "value", span),
                    span,
                ),
                success,
                failure,
                span,
            ))]
        } else {
            return Ok(None);
        }))
    }
    fn reverse_result(
        &mut self,
        list: &Ty,
        value: ast::Expr,
        span: Span,
    ) -> Result<ast::Expr, Diagnostic> {
        let signature = Ty::Function(
            vec![
                ("input".into(), list.clone()),
                ("onto".into(), list.clone()),
            ],
            Box::new(list.clone()),
            0,
        );
        let reverse = self.helper("_reverse", &signature, span)?;
        let empty = self.constructed(list, 0, None, span)?;
        Ok(call(
            &reverse,
            vec![("input".into(), value), ("onto".into(), empty)],
            span,
        ))
    }
    fn prepend(
        &mut self,
        list: &Ty,
        head: ast::Expr,
        tail: ast::Expr,
        span: Span,
    ) -> Result<ast::Expr, Diagnostic> {
        let Ty::Named(_, args) = list else {
            return Err(crate::failures::internal(
                crate::failures::Check::ListTypeExpected,
                "R039",
                span,
            ));
        };
        let pair = self.pair_value(&args[0], list, head, tail, span)?;
        self.constructed(list, 1, Some(pair), span)
    }
    fn query_map_body(
        &mut self,
        operation: &str,
        signature: &Ty,
        span: Span,
    ) -> Result<Vec<ast::Statement>, Diagnostic> {
        let Ty::Function(parameters, output, _) = signature else {
            unreachable!()
        };
        let input = &parameters[0].1;
        let callback = &parameters[1].1;
        let output = output.as_ref();
        let Ty::Function(_, mapped, _) = callback else {
            return Err(crate::failures::internal(
                crate::failures::Check::QueryCallbackTypeExpected,
                "R039",
                span,
            ));
        };
        let Ty::Named(_, input_args) = input else {
            unreachable!()
        };
        let element = &input_args[0];
        let dispatch = self.dispatch_name(callback, span)?;
        let head = field(name("_link", span), "left", span);
        let tail = field(name("_link", span), "right", span);
        let accumulated = field(name("_state", span), "right", span);
        let called = call(
            &dispatch,
            vec![
                (callee_label(callback), name("_arg1", span)),
                ("item".into(), head.clone()),
            ],
            span,
        );
        let result = if operation == "_query_decorate" {
            self.pair_value(mapped, element, name("_mapped", span), head.clone(), span)?
        } else if operation == "_query_filter" {
            head
        } else {
            name("_mapped", span)
        };
        let pushed = self.prepend(output, result, accumulated.clone(), span)?;
        let selected = if operation == "_query_filter" {
            conditional(name("_mapped", span), pushed, accumulated.clone(), span)
        } else {
            pushed
        };
        let advance = self.pair_value(input, output, tail, selected, span)?;
        let completed = self.reverse_result(output, accumulated, span)?;
        let empty = self.constructed(output, 0, None, span)?;
        let initial = self.pair_value(input, output, name("_arg0", span), empty, span)?;
        let (owner, empty) = self.case_name(input, 0, span)?;
        let (_, cons) = self.case_name(input, 1, span)?;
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
    fn quantifier_body(
        &mut self,
        mode: &str,
        signature: &Ty,
        span: Span,
    ) -> Result<Vec<ast::Statement>, Diagnostic> {
        let Ty::Function(parameters, _, _) = signature else {
            unreachable!()
        };
        let counted = mode.starts_with("count_") || mode.starts_with("percent_");
        let offset = usize::from(counted);
        let input = &parameters[offset].1;
        let callback = &parameters[offset + 1].1;
        let counts = Ty::pair(Ty::Int, Ty::Int);
        let initial_counts =
            self.pair_value(&Ty::Int, &Ty::Int, integer(0, span), integer(0, span), span)?;
        let initial = self.pair_value(
            input,
            &counts,
            name(format!("_arg{offset}"), span),
            initial_counts,
            span,
        )?;
        let totals = field(name("_state", span), "right", span);
        let k = field(totals.clone(), "left", span);
        let n = field(totals, "right", span);
        let comparison = |mode: &str, a, b| {
            binary(
                match mode {
                    "ge" => ast::Binary::GreaterEqual,
                    "le" => ast::Binary::LessEqual,
                    "gt" => ast::Binary::Greater,
                    "lt" => ast::Binary::Less,
                    _ => ast::Binary::Equal,
                },
                a,
                b,
                span,
            )
        };
        let completed = if let Some(bound) = mode.strip_prefix("count_") {
            comparison(bound, k.clone(), field(name("_arg0", span), "value", span))
        } else if let Some(bound) = mode.strip_prefix("percent_") {
            let left = binary(
                ast::Binary::Multiply,
                call("as number", vec![("value".into(), k.clone())], span),
                ast::Expr::new(ast::ExprKind::Number("100.0".into()), span),
                span,
            );
            let right = binary(
                ast::Binary::Multiply,
                name("_arg0", span),
                call("as number", vec![("value".into(), n.clone())], span),
                span,
            );
            binary(
                ast::Binary::And,
                binary(ast::Binary::Greater, n.clone(), integer(0, span), span),
                comparison(bound, left, right),
                span,
            )
        } else if mode.starts_with("all_") {
            binary(ast::Binary::Equal, k.clone(), n.clone(), span)
        } else if mode.starts_with("any_") {
            binary(ast::Binary::Greater, k.clone(), integer(0, span), span)
        } else {
            binary(ast::Binary::Equal, k.clone(), integer(0, span), span)
        };
        let dispatch = self.dispatch_name(callback, span)?;
        let checked = call(
            &dispatch,
            vec![
                (
                    callee_label(callback),
                    name(format!("_arg{}", offset + 1), span),
                ),
                ("item".into(), field(name("_link", span), "left", span)),
            ],
            span,
        );
        let increment = conditional(
            name("_matches", span),
            integer(1, span),
            integer(0, span),
            span,
        );
        let advanced_counts = self.pair_value(
            &Ty::Int,
            &Ty::Int,
            binary(ast::Binary::Add, k, increment, span),
            binary(ast::Binary::Add, n, integer(1, span), span),
            span,
        )?;
        let advanced = self.pair_value(
            input,
            &counts,
            field(name("_link", span), "right", span),
            advanced_counts,
            span,
        )?;
        let advance = next(advanced, span);
        let continuation = if mode.ends_with("short") {
            if mode.starts_with("all_") {
                ast::Statement::Match(bool_match(
                    name("_matches", span),
                    vec![advance],
                    vec![finish(bool_expr(false, span), span)],
                    span,
                ))
            } else {
                ast::Statement::Match(bool_match(
                    name("_matches", span),
                    vec![finish(bool_expr(mode.starts_with("any_"), span), span)],
                    vec![advance],
                    span,
                ))
            }
        } else {
            advance
        };
        let (owner, empty) = self.case_name(input, 0, span)?;
        let (_, cons) = self.case_name(input, 1, span)?;
        let matched = match_expr(
            field(name("_state", span), "left", span),
            vec![
                case_arm(&owner, &empty, None, vec![finish(completed, span)], span),
                case_arm(
                    &owner,
                    &cons,
                    Some("_link".into()),
                    vec![let_stmt("_matches", checked, span), continuation],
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
    fn join_body(
        &mut self,
        operation: &str,
        signature: &Ty,
        span: Span,
    ) -> Result<Vec<ast::Statement>, Diagnostic> {
        let Ty::Function(parameters, output, _) = signature else {
            unreachable!()
        };
        let left = &parameters[0].1;
        let right = &parameters[1].1;
        let callback = &parameters[2].1;
        let output = output.as_ref();
        let Ty::Named(_, left_args) = left else {
            unreachable!()
        };
        let Ty::Named(_, right_args) = right else {
            unreachable!()
        };
        let le = &left_args[0];
        let re = &right_args[0];
        let is_left = operation == "_query_left_join";
        let stored_right = if is_left {
            Ty::option(re.clone())
        } else {
            re.clone()
        };
        let inner_acc = Ty::pair(output.clone(), Ty::Bool);
        let outer_tail = field(name("_left_link", span), "right", span);
        let left_value = field(name("_left_link", span), "left", span);
        let right_value = field(name("_right_link", span), "left", span);
        let stored = if is_left {
            self.constructed(&stored_right, 0, Some(right_value.clone()), span)?
        } else {
            right_value.clone()
        };
        let pair = self.pair_value(le, &stored_right, left_value.clone(), stored, span)?;
        let inner_totals = field(name("_join_state", span), "right", span);
        let accumulated = field(inner_totals.clone(), "left", span);
        let matched = field(inner_totals, "right", span);
        let pushed = self.prepend(output, pair, accumulated.clone(), span)?;
        let selected = conditional(name("_joined", span), pushed, accumulated.clone(), span);
        let inner_next_counts = self.pair_value(
            output,
            &Ty::Bool,
            selected,
            binary(
                ast::Binary::Or,
                matched.clone(),
                name("_joined", span),
                span,
            ),
            span,
        )?;
        let inner_next = self.pair_value(
            right,
            &inner_acc,
            field(name("_right_link", span), "right", span),
            inner_next_counts,
            span,
        )?;
        let inner_finish = if is_left {
            let absent = self.constructed(&stored_right, 1, None, span)?;
            let pair = self.pair_value(le, &stored_right, left_value.clone(), absent, span)?;
            let pushed = self.prepend(output, pair, accumulated.clone(), span)?;
            conditional(matched, accumulated, pushed, span)
        } else {
            accumulated
        };
        let dispatch = self.dispatch_name(callback, span)?;
        let test = call(
            &dispatch,
            vec![
                (callee_label(callback), name("_arg2", span)),
                ("left".into(), left_value),
                ("right".into(), right_value),
            ],
            span,
        );
        let (ro, re0) = self.case_name(right, 0, span)?;
        let (_, re1) = self.case_name(right, 1, span)?;
        let inner_match = match_expr(
            field(name("_join_state", span), "left", span),
            vec![
                case_arm(&ro, &re0, None, vec![finish(inner_finish, span)], span),
                case_arm(
                    &ro,
                    &re1,
                    Some("_right_link".into()),
                    vec![let_stmt("_joined", test, span), next(inner_next, span)],
                    span,
                ),
            ],
            span,
        );
        let inner_counts = self.pair_value(
            output,
            &Ty::Bool,
            field(name("_state", span), "right", span),
            bool_expr(false, span),
            span,
        )?;
        let inner_initial =
            self.pair_value(right, &inner_acc, name("_arg1", span), inner_counts, span)?;
        let inner = repeat_as(
            "_join_state",
            inner_initial,
            vec![ast::Statement::Match(inner_match)],
            span,
        );
        let outer_next =
            self.pair_value(left, output, outer_tail, name("_inner_result", span), span)?;
        let complete =
            self.reverse_result(output, field(name("_state", span), "right", span), span)?;
        let (lo, lc0) = self.case_name(left, 0, span)?;
        let (_, lc1) = self.case_name(left, 1, span)?;
        let matched = match_expr(
            field(name("_state", span), "left", span),
            vec![
                case_arm(&lo, &lc0, None, vec![finish(complete, span)], span),
                case_arm(
                    &lo,
                    &lc1,
                    Some("_left_link".into()),
                    vec![
                        let_stmt("_inner_result", inner, span),
                        next(outer_next, span),
                    ],
                    span,
                ),
            ],
            span,
        );
        let empty = self.constructed(output, 0, None, span)?;
        let initial = self.pair_value(left, output, name("_arg0", span), empty, span)?;
        Ok(vec![return_stmt(repeat(
            initial,
            vec![ast::Statement::Match(matched)],
            span,
        ))])
    }
    fn rule_body(
        &mut self,
        operation: &str,
        signature: &Ty,
        span: Span,
    ) -> Result<Vec<ast::Statement>, Diagnostic> {
        let (mode, rule) = operation.split_once(':').ok_or_else(|| {
            crate::failures::internal(crate::failures::Check::RuleHelperIdentity, "R031", span)
        })?;
        let info = self
            .checker
            .rules
            .get(rule)
            .ok_or_else(|| {
                crate::failures::internal(crate::failures::Check::MissingRuleIdentity, "R031", span)
            })?
            .clone();
        let Ty::Function(parameters, output, _) = signature else {
            unreachable!()
        };
        let subject = &parameters[0].1;
        let normalized_subject = self.syntax_type(subject, span)?;
        let subject_name = match &normalized_subject {
            ast::Type::Int => "Int",
            ast::Type::Number => "Number",
            ast::Type::String => "String",
            ast::Type::Bool => "Bool",
            ast::Type::Unit => "Unit",
            ast::Type::Named(name) => name.name.as_str(),
            _ => unreachable!("normalized rule subject"),
        };
        let origin = self
            .checker
            .standard_intrinsics
            .symbols
            .get(&(rava_source::identity::SymbolKind::Rule, rule.into()))
            .ok_or_else(|| {
                crate::failures::internal(crate::failures::Check::MissingRuleIdentity, "R031", span)
            })?
            .clone();
        if self
            .rules
            .get(&origin.key)
            .is_none_or(|subjects| !subjects.contains_key(subject_name))
        {
            let size = origin
                .key
                .field_bytes(65_536)
                .map_err(|_| {
                    type_diagnostics::limit("rule metadata bytes", 65_536, 65_537, "R068", span)
                })?
                .saturating_mul(2)
                .saturating_add(info.fingerprint.len())
                .saturating_add(subject_name.len().saturating_mul(2))
                .saturating_add(std::mem::size_of::<NormalizedRule>());
            self.form_bytes = self.form_bytes.saturating_add(size);
            if self.form_bytes > 1_048_576 {
                return Err(type_diagnostics::limit(
                    "type metadata bytes",
                    1_048_576,
                    self.form_bytes,
                    "R068",
                    span,
                ));
            }
            self.rules.entry(origin.key.clone()).or_default().insert(
                subject_name.to_owned(),
                NormalizedRule {
                    origin: origin.clone(),
                    fingerprint: info.fingerprint.clone(),
                    subject: normalized_subject,
                },
            );
        }
        let callback = &parameters[1].1;
        let target = self.request_function(info.function, vec![], span)?;
        self.closure(
            &Target::Named(info.function, vec![]),
            &[],
            callback,
            &BTreeMap::new(),
            span,
        )?;
        let site_key = format!("function:{}:{:?}", info.function, Vec::<Ty>::new());
        let dispatch = &self.dispatches[callback];
        let site = dispatch.sites[dispatch.keys[&site_key]].clone();
        let owner = self.output.variants[dispatch.variant].name.clone();
        let mut arguments: Vec<_> = site
            .fields
            .iter()
            .enumerate()
            .map(|(i, _)| {
                (
                    capture_label(callback, i),
                    field(name("_rule_captures", span), &format!("capture{i}"), span),
                )
            })
            .collect();
        arguments.push(("value".into(), name("_arg0", span)));
        let checked = match_expr(
            name("_arg1", span),
            vec![
                case_arm(
                    &owner,
                    &site.case,
                    site.environment.as_ref().map(|_| "_rule_captures".into()),
                    vec![ast::Statement::Yield(call(&target, arguments, span))],
                    span,
                ),
                ast::MatchArm {
                    pattern: ast::Pattern {
                        kind: ast::PatternKind::Anything,
                        span,
                    },
                    guard: None,
                    statements: vec![ast::Statement::CoreTrap(span)],
                    span,
                },
            ],
            span,
        );
        let qualified = self
            .checker
            .module
            .domain
            .as_ref()
            .map_or_else(|| rule.to_owned(), |domain| format!("{domain}.{rule}"));
        let result = self.syntax_type(&Ty::named("Text", vec![]), span)?;
        // What failed, from the rule's explanation function; the constant names the rule when a
        // rule has none.
        let said = match info.explanation {
            Some(index) => {
                let explain = self.request_function(index, vec![], span)?;
                call(&explain, vec![("value".into(), name("_arg0", span))], span)
            }
            None => text(&format!("Required rule: {qualified}"), span),
        };
        let explanation = ast::Expr::new(
            ast::ExprKind::Intrinsic(Box::new(ast::IntrinsicExpr {
                operation: ast::Intrinsic::Collection(69),
                arguments: vec![said],
                result,
            })),
            span,
        );
        let evidence = info.evidence.ok_or_else(|| {
            crate::failures::internal(crate::failures::Check::MissingRuleIdentity, "R031", span)
        })?;
        let evidence = self.request_function(evidence, vec![], span)?;
        let identity = vec![
            ("rule_name".into(), text(&qualified, span)),
            ("rule_fingerprint".into(), text(&info.fingerprint, span)),
            ("explanation".into(), explanation),
            (
                "evidence".into(),
                call(&evidence, vec![("value".into(), name("_arg0", span))], span),
            ),
        ];
        if mode == "_rule_must" {
            let Ty::Named(_, outcome) = output.as_ref() else {
                unreachable!()
            };
            let validated = self.type_name(&outcome[0], span)?;
            let checked_value = record(
                &validated,
                vec![("value".into(), name("_arg0", span))],
                span,
            );
            let success = self.constructed(output, 0, Some(checked_value), span)?;
            let violation = self.type_name(&outcome[1], span)?;
            let mut fields = vec![("subject".into(), name("_arg0", span))];
            fields.extend(identity);
            let failure_value = record(&violation, fields, span);
            let failure = self.constructed(output, 1, Some(failure_value), span)?;
            Ok(vec![return_stmt(conditional(
                checked, success, failure, span,
            ))])
        } else {
            let concern = Ty::named("Concern", vec![]);
            let concerns = Ty::list(concern.clone());
            let owner = self.type_name(&concern, span)?;
            let value = record(&owner, identity, span);
            let empty = self.constructed(&concerns, 0, None, span)?;
            let nonempty = self.prepend(&concerns, value, empty.clone(), span)?;
            let reports = conditional(checked, empty, nonempty, span);
            let assessment =
                self.type_name(&Ty::named("Assessment", vec![subject.clone()]), span)?;
            Ok(vec![return_stmt(record(
                &assessment,
                vec![
                    ("value".into(), name("_arg0", span)),
                    ("concerns".into(), reports),
                ],
                span,
            ))])
        }
    }
}
