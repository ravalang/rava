//! What a failed rule says: the part of the rule that was false, as written, and for a quantity
//! how many members were checked, how many held and which positions decided it. The explanation
//! is a pure function of the rule's subject, evaluated only when `must` or `should` fails, and it
//! never contains the subject's values.
use super::*;

impl Checker<'_> {
    /// The checked body of a rule's explanation function: a String for the subject bound to `it`
    /// in `ctx`.
    pub(super) fn rule_explanation(
        &mut self,
        name: &str,
        rule: &narrative::RuleInfo,
        ctx: &mut Context,
    ) -> Result<Expr, Diagnostic> {
        let span = rule.declaration.span;
        let shown = self.authored_rule_name(name).to_owned();
        let prefix = self.text(&format!("{shown}: "), span);
        let body = match &rule.declaration.body {
            ast::RuleBody::Sentence { mode, members, .. } => {
                self.sentence_explanation(&shown, mode, members, rule, ctx)?
            }
            ast::RuleBody::Predicate { .. } => self.part_explanation(&rule.predicate, ctx)?,
        };
        Ok(self.joined(vec![prefix, body]))
    }

    /// The checked body of a rule's evidence function: the same deciding part as the
    /// explanation, as a `RuleEvidence` value a program can read.
    pub(super) fn rule_evidence(
        &mut self,
        rule: &narrative::RuleInfo,
        ctx: &mut Context,
    ) -> Result<Expr, Diagnostic> {
        match &rule.declaration.body {
            ast::RuleBody::Sentence { mode, members, .. } => {
                let span = rule.declaration.span;
                let needed = format!("{} {members}", sentence_bound(self, mode));
                let ast::ExprKind::Narrative(narrative) = &rule.predicate.kind else {
                    return self.plain_evidence(&self.written(&rule.predicate), span, ctx);
                };
                let ast::NarrativeExpr::Quantifier(quantifier) = &**narrative else {
                    return self.plain_evidence(&self.written(&rule.predicate), span, ctx);
                };
                let part = self.written(&rule.predicate);
                self.quantity_evidence(quantifier, part, needed, span, ctx)
            }
            ast::RuleBody::Predicate { .. } => self.part_evidence(&rule.predicate, ctx),
        }
    }

    fn part_evidence(&mut self, part: &ast::Expr, ctx: &mut Context) -> Result<Expr, Diagnostic> {
        match &part.kind {
            ast::ExprKind::Binary(ast::Binary::And, left, right) => {
                let condition = self.expr(left, ctx, Some(Ty::Bool))?;
                let otherwise = self.part_evidence(left, ctx)?;
                let then = self.part_evidence(right, ctx)?;
                Ok(Expr {
                    exits: local(),
                    span: part.span,
                    ty: evidence_type(),
                    kind: Kind::Conditional(
                        Box::new(condition),
                        Box::new(then),
                        Box::new(otherwise),
                    ),
                })
            }
            ast::ExprKind::Narrative(narrative) => match &**narrative {
                ast::NarrativeExpr::Quantifier(quantifier) => {
                    let needed = quantity_bound(self, &quantifier.mode);
                    let written = self.written(part);
                    self.quantity_evidence(quantifier, written, needed, part.span, ctx)
                }
                _ => self.plain_evidence(&self.written(part), part.span, ctx),
            },
            _ => self.plain_evidence(&self.written(part), part.span, ctx),
        }
    }

    fn quantity_evidence(
        &mut self,
        quantifier: &ast::QuantifierExpr,
        part: String,
        needed: String,
        span: Span,
        ctx: &mut Context,
    ) -> Result<Expr, Diagnostic> {
        let collection = self.expr(&quantifier.input, ctx, None)?;
        let collection_ty = self.solver.resolve_checked(&collection.ty, span)?;
        let checked = self.internal_call(
            "size",
            vec![("of".into(), collection)],
            Ty::named("Nat", vec![]),
            0,
        );
        let unqualified = matches!(quantifier.predicate.kind, ast::ExprKind::Bool(true));
        let (held, positions) = if self.solver.outer_name(&collection_ty) == Some("List") {
            let held = self.holder_count(quantifier, span, ctx)?;
            let positions = if unqualified {
                self.no_positions(span, ctx)?
            } else {
                let flags = self.held_flags(quantifier, span, ctx)?;
                let deciding = deciding_holders(&quantifier.mode);
                let deciding = match deciding {
                    Some(value) => self.literal(ast::ExprKind::Bool(value), Ty::Bool, span),
                    None => {
                        let ast::QuantifierMode::Count(_, count) = &quantifier.mode else {
                            unreachable!("only an exact count decides at run time")
                        };
                        let too_many = ast::Expr::new(
                            ast::ExprKind::Binary(
                                ast::Binary::Greater,
                                Box::new(holder_count_query(quantifier, span)),
                                Box::new(count.clone()),
                            ),
                            span,
                        );
                        self.expr(&too_many, ctx, Some(Ty::Bool))?
                    }
                };
                self.internal_call(
                    "_collection_402",
                    vec![("held".into(), flags), ("deciding".into(), deciding)],
                    Ty::list(Ty::named("Position", vec![])),
                    0,
                )
            };
            (held, positions)
        } else if unqualified {
            let collection = self.expr(&quantifier.input, ctx, None)?;
            let held = self.internal_call(
                "size",
                vec![("of".into(), collection)],
                Ty::named("Nat", vec![]),
                0,
            );
            (held, self.no_positions(span, ctx)?)
        } else {
            (self.zero(span, ctx)?, self.no_positions(span, ctx)?)
        };
        let part = self.text(&part, span);
        let needed = self.text(&needed, span);
        Ok(self.evidence(part, checked, held, needed, positions, span))
    }

    fn plain_evidence(
        &mut self,
        part: &str,
        span: Span,
        ctx: &mut Context,
    ) -> Result<Expr, Diagnostic> {
        let part = self.text(part, span);
        let checked = self.zero(span, ctx)?;
        let held = self.zero(span, ctx)?;
        let needed = self.text("", span);
        let positions = self.no_positions(span, ctx)?;
        Ok(self.evidence(part, checked, held, needed, positions, span))
    }

    fn evidence(
        &self,
        part: Expr,
        checked: Expr,
        held: Expr,
        needed: Expr,
        positions: Expr,
        span: Span,
    ) -> Expr {
        Expr {
            exits: local(),
            span,
            ty: evidence_type(),
            kind: Kind::Record(vec![
                ("part".into(), part),
                ("checked".into(), checked),
                ("held".into(), held),
                ("needed".into(), needed),
                ("positions".into(), positions),
            ]),
        }
    }

    fn zero(&mut self, span: Span, ctx: &mut Context) -> Result<Expr, Diagnostic> {
        let zero = ast::Expr::new(ast::ExprKind::Integer("0".into()), span);
        self.expr(&zero, ctx, Some(Ty::named("Nat", vec![])))
    }

    fn no_positions(&mut self, span: Span, ctx: &mut Context) -> Result<Expr, Diagnostic> {
        let empty = ast::Expr::new(ast::ExprKind::List(vec![]), span);
        self.expr(&empty, ctx, Some(Ty::list(Ty::named("Position", vec![]))))
    }

    /// The first false part of a predicate, following conjunctions in evaluation order.
    fn part_explanation(
        &mut self,
        part: &ast::Expr,
        ctx: &mut Context,
    ) -> Result<Expr, Diagnostic> {
        match &part.kind {
            ast::ExprKind::Binary(ast::Binary::And, left, right) => {
                let condition = self.expr(left, ctx, Some(Ty::Bool))?;
                let otherwise = self.part_explanation(left, ctx)?;
                let then = self.part_explanation(right, ctx)?;
                Ok(Expr {
                    exits: local(),
                    span: part.span,
                    ty: Ty::String,
                    kind: Kind::Conditional(
                        Box::new(condition),
                        Box::new(then),
                        Box::new(otherwise),
                    ),
                })
            }
            ast::ExprKind::Narrative(narrative) => match &**narrative {
                ast::NarrativeExpr::Quantifier(quantifier) => {
                    self.quantity_explanation(quantifier, part.span, ctx)
                }
                _ => Ok(self.false_part(part)),
            },
            _ => Ok(self.false_part(part)),
        }
    }

    fn false_part(&self, part: &ast::Expr) -> Expr {
        let written = self.written(part);
        self.text(&format!("`{written}` is false."), part.span)
    }

    /// `at least 90% of `it.expenses` must satisfy `expense.receipt`; 3 of 5 do (60%).
    /// Positions 3 and 4 do not.`
    fn quantity_explanation(
        &mut self,
        quantifier: &ast::QuantifierExpr,
        span: Span,
        ctx: &mut Context,
    ) -> Result<Expr, Diagnostic> {
        let input = self.written(&quantifier.input);
        let predicate = self.written(&quantifier.predicate);
        let (bound, verb) = match &quantifier.mode {
            ast::QuantifierMode::All => ("all".to_owned(), "must"),
            ast::QuantifierMode::Any => ("at least one".to_owned(), "must"),
            ast::QuantifierMode::None => ("none".to_owned(), "may"),
            ast::QuantifierMode::Most => ("most".to_owned(), "must"),
            ast::QuantifierMode::Count(bound, count) => (
                format!("{} {}", bound_words(*bound), self.written(count)),
                "must",
            ),
            ast::QuantifierMode::Percent(bound, raw, _) => {
                (format!("{} {raw}%", bound_words(*bound)), "must")
            }
        };
        let lead = self.text(
            &format!("{bound} of `{input}` {verb} satisfy `{predicate}`; "),
            span,
        );
        let collection = self.expr(&quantifier.input, ctx, None)?;
        let collection_ty = self.solver.resolve_checked(&collection.ty, span)?;
        if self.solver.outer_name(&collection_ty) != Some("List") {
            let size = self.internal_call(
                "size",
                vec![("of".into(), collection)],
                Ty::named("Nat", vec![]),
                0,
            );
            let size = self.count_text(size);
            let checked = self.text(" checked.", span);
            return Ok(self.joined(vec![lead, size, checked]));
        }
        let held = self.held_flags(quantifier, span, ctx)?;
        let deciding = match &quantifier.mode {
            ast::QuantifierMode::All | ast::QuantifierMode::Most => false,
            ast::QuantifierMode::Any | ast::QuantifierMode::None => true,
            ast::QuantifierMode::Count(bound, count) => match bound {
                ast::CountBound::AtLeast | ast::CountBound::MoreThan => false,
                ast::CountBound::AtMost | ast::CountBound::FewerThan => true,
                ast::CountBound::Exactly => {
                    // Whichever side is too large decides an exact count.
                    let too_many = ast::Expr::new(
                        ast::ExprKind::Binary(
                            ast::Binary::Greater,
                            Box::new(holder_count_query(quantifier, span)),
                            Box::new(count.clone()),
                        ),
                        span,
                    );
                    let too_many = self.expr(&too_many, ctx, Some(Ty::Bool))?;
                    let detail = self.internal_call(
                        "_collection_401",
                        vec![("held".into(), held), ("deciding".into(), too_many)],
                        Ty::String,
                        0,
                    );
                    return Ok(self.joined(vec![lead, detail]));
                }
            },
            ast::QuantifierMode::Percent(bound, ..) => {
                matches!(bound, ast::CountBound::AtMost | ast::CountBound::FewerThan)
            }
        };
        let deciding = self.literal(ast::ExprKind::Bool(deciding), Ty::Bool, span);
        let detail = self.internal_call(
            "_collection_401",
            vec![("held".into(), held), ("deciding".into(), deciding)],
            Ty::String,
            0,
        );
        Ok(self.joined(vec![lead, detail]))
    }

    /// `a valid team must have at least 2 administrators; it has 1 (distinct values).`, or for
    /// `only`, `no` and a share, `…; 3 of 5 do (60%). Positions 3 and 4 do not.`
    fn sentence_explanation(
        &mut self,
        shown: &str,
        mode: &ast::QuantifierMode,
        members: &str,
        rule: &narrative::RuleInfo,
        ctx: &mut Context,
    ) -> Result<Expr, Diagnostic> {
        let span = rule.declaration.span;
        let bound = match mode {
            ast::QuantifierMode::All => "only".to_owned(),
            ast::QuantifierMode::None => "no".to_owned(),
            ast::QuantifierMode::Count(bound, count) => {
                format!("{} {}", bound_words(*bound), self.written(count))
            }
            ast::QuantifierMode::Percent(bound, raw, _) => {
                format!("{} {raw}%", bound_words(*bound))
            }
            _ => String::new(),
        };
        let article = if shown.starts_with(['a', 'e', 'i', 'o', 'u']) {
            "an"
        } else {
            "a"
        };
        let lead = self.text(
            &format!("{article} {shown} must have {bound} {members}; "),
            span,
        );
        let ast::ExprKind::Narrative(narrative) = &rule.predicate.kind else {
            return Ok(self.joined(vec![lead, self.text("it does not.", span)]));
        };
        let ast::NarrativeExpr::Quantifier(quantifier) = &**narrative else {
            return Ok(self.joined(vec![lead, self.text("it does not.", span)]));
        };
        let collection = self.expr(&quantifier.input, ctx, None)?;
        let collection_ty = self.solver.resolve_checked(&collection.ty, span)?;
        let distinct = self.solver.outer_name(&collection_ty) == Some("Set");
        let qualified = !matches!(quantifier.predicate.kind, ast::ExprKind::Bool(true));
        // `only`, `no` and a share are answered as a quantity is: how many of how many, and the
        // members that decided it. A bare count would not say what the share was taken of.
        let shared = matches!(
            mode,
            ast::QuantifierMode::All | ast::QuantifierMode::None | ast::QuantifierMode::Percent(..)
        );
        if shared && qualified && self.solver.outer_name(&collection_ty) == Some("List") {
            let held = self.held_flags(quantifier, span, ctx)?;
            let deciding = match mode {
                ast::QuantifierMode::None => true,
                ast::QuantifierMode::Percent(bound, ..) => {
                    matches!(bound, ast::CountBound::AtMost | ast::CountBound::FewerThan)
                }
                _ => false,
            };
            let deciding = self.literal(ast::ExprKind::Bool(deciding), Ty::Bool, span);
            let detail = self.internal_call(
                "_collection_401",
                vec![("held".into(), held), ("deciding".into(), deciding)],
                Ty::String,
                0,
            );
            return Ok(self.joined(vec![lead, detail]));
        }
        let count = if !qualified {
            self.internal_call(
                "size",
                vec![("of".into(), collection)],
                Ty::named("Nat", vec![]),
                0,
            )
        } else if !distinct {
            self.holder_count(quantifier, span, ctx)?
        } else {
            return Ok(self.joined(vec![lead, self.text("it does not.", span)]));
        };
        let has = self.text("it has ", span);
        let count = self.count_text(count);
        let end = self.text(if distinct { " (distinct values)." } else { "." }, span);
        Ok(self.joined(vec![lead, has, count, end]))
    }

    /// Whether each member satisfies the quantifier's predicate, in list order.
    fn held_flags(
        &mut self,
        quantifier: &ast::QuantifierExpr,
        span: Span,
        ctx: &mut Context,
    ) -> Result<Expr, Diagnostic> {
        let query = ast::Expr::new(
            ast::ExprKind::Narrative(Box::new(ast::NarrativeExpr::Query(ast::QueryExpr {
                input: quantifier.input.clone(),
                binding: quantifier.binding.clone(),
                parallel: false,
                stages: vec![ast::QueryStage::Map(
                    quantifier.predicate.clone(),
                    ("_held".into(), span),
                )],
            }))),
            span,
        );
        self.expr(&query, ctx, None)
    }

    /// How many members satisfy the quantifier's predicate.
    fn holder_count(
        &mut self,
        quantifier: &ast::QuantifierExpr,
        span: Span,
        ctx: &mut Context,
    ) -> Result<Expr, Diagnostic> {
        self.expr(&holder_count_query(quantifier, span), ctx, None)
    }

    fn count_text(&self, count: Expr) -> Expr {
        self.internal_call(
            "_collection_400",
            vec![("value".into(), count)],
            Ty::String,
            0,
        )
    }

    fn text(&self, value: &str, span: Span) -> Expr {
        self.literal(ast::ExprKind::String(value.into()), Ty::String, span)
    }

    fn literal(&self, kind: ast::ExprKind, ty: Ty, span: Span) -> Expr {
        Expr {
            kind: Kind::Literal(kind),
            ty,
            span,
            exits: local(),
        }
    }

    fn joined(&self, parts: Vec<Expr>) -> Expr {
        let mut parts = parts.into_iter();
        let first = parts.next().expect("an explanation has a part");
        parts.fold(first, |left, right| {
            self.internal_call(
                "concatenate",
                vec![("left".into(), left), ("right".into(), right)],
                Ty::String,
                0,
            )
        })
    }

    /// The source of a part as written, rebuilt from its tokens with ordinary spacing. A chain
    /// link (`and is not 13`) is shown with its subject: `it is not 13`.
    fn written(&self, part: &ast::Expr) -> String {
        let text = self.written_at(part.span);
        let continues_subject = matches!(
            &part.kind,
            ast::ExprKind::Binary(_, left, _)
                if matches!(&left.kind, ast::ExprKind::Name(name) if name == "it")
                    && left.span.range().is_empty()
        );
        if continues_subject {
            format!("it {text}")
        } else {
            text
        }
    }

    /// The source within `span` as written, rebuilt from its tokens with ordinary spacing; empty
    /// when the tokens are not at hand.
    pub(super) fn written_at(&self, span: Span) -> String {
        let Ok(module) = self.module.checking() else {
            return String::new();
        };
        let range = span.range();
        let mut text = String::new();
        let mut previous = None::<&ast::Kind>;
        for token in module.tokens.iter().filter(|token| {
            token.span.file() == span.file()
                && token.span.revision() == span.revision()
                && token.span.range().start >= range.start
                && token.span.range().end <= range.end
        }) {
            let piece = match &token.kind {
                ast::Kind::Word(word) | ast::Kind::Phrase(word) => word.clone(),
                ast::Kind::Integer(value) | ast::Kind::Number(value) => value.clone(),
                ast::Kind::String(value) => format!("{value:?}"),
                ast::Kind::Symbol(symbol) => symbol.to_string(),
                ast::Kind::Compare(symbol) => (*symbol).to_owned(),
                ast::Kind::Possessive => "'s".into(),
                _ => continue,
            };
            let tight_before = matches!(
                &token.kind,
                ast::Kind::Symbol(')' | ']' | '}' | ',' | '.' | '?' | ':' | '%')
                    | ast::Kind::Possessive
            );
            let tight_after = matches!(previous, Some(ast::Kind::Symbol('(' | '[' | '{' | '.')));
            if !text.is_empty() && !tight_before && !tight_after {
                text.push(' ');
            }
            text.push_str(&piece);
            previous = Some(&token.kind);
        }
        text
    }
}

fn bound_words(bound: ast::CountBound) -> &'static str {
    match bound {
        ast::CountBound::AtLeast => "at least",
        ast::CountBound::AtMost => "at most",
        ast::CountBound::Exactly => "exactly",
        ast::CountBound::MoreThan => "more than",
        ast::CountBound::FewerThan => "fewer than",
    }
}

/// `from input as member keep those where predicate then calculate count`.
fn holder_count_query(quantifier: &ast::QuantifierExpr, span: Span) -> ast::Expr {
    ast::Expr::new(
        ast::ExprKind::Narrative(Box::new(ast::NarrativeExpr::Query(ast::QueryExpr {
            input: quantifier.input.clone(),
            binding: quantifier.binding.clone(),
            parallel: false,
            stages: vec![
                ast::QueryStage::Filter(quantifier.predicate.clone()),
                ast::QueryStage::Aggregate(ast::Aggregate::Count, None, span),
            ],
        }))),
        span,
    )
}

fn evidence_type() -> Ty {
    Ty::named("RuleEvidence", vec![])
}

/// Whether the members that satisfy the predicate decide a failed quantity (`Some(true)`), the
/// ones that do not (`Some(false)`), or, for an exact count, whichever side is too large (`None`).
fn deciding_holders(mode: &ast::QuantifierMode) -> Option<bool> {
    match mode {
        ast::QuantifierMode::All | ast::QuantifierMode::Most => Some(false),
        ast::QuantifierMode::Any | ast::QuantifierMode::None => Some(true),
        ast::QuantifierMode::Count(ast::CountBound::Exactly, _) => None,
        ast::QuantifierMode::Count(bound, _) | ast::QuantifierMode::Percent(bound, ..) => Some(
            matches!(bound, ast::CountBound::AtMost | ast::CountBound::FewerThan),
        ),
    }
}

fn quantity_bound(checker: &Checker<'_>, mode: &ast::QuantifierMode) -> String {
    match mode {
        ast::QuantifierMode::All => "all".into(),
        ast::QuantifierMode::Any => "at least one".into(),
        ast::QuantifierMode::None => "none".into(),
        ast::QuantifierMode::Most => "most".into(),
        ast::QuantifierMode::Count(bound, count) => {
            format!("{} {}", bound_words(*bound), checker.written(count))
        }
        ast::QuantifierMode::Percent(bound, raw, _) => format!("{} {raw}%", bound_words(*bound)),
    }
}

fn sentence_bound(checker: &Checker<'_>, mode: &ast::QuantifierMode) -> String {
    match mode {
        ast::QuantifierMode::All => "only".into(),
        ast::QuantifierMode::None => "no".into(),
        other => quantity_bound(checker, other),
    }
}
