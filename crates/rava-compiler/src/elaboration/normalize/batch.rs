//! Sequential stop semantics retain completed values, failure index and untouched suffix.
use super::prelude::{finish, next, repeat};
use super::*;
impl Normalizer<'_, '_> {
    pub(super) fn until_body(
        &mut self,
        signature: &Ty,
        span: Span,
    ) -> Result<Vec<ast::Statement>, Diagnostic> {
        let Ty::Function(params, output, _) = signature else {
            unreachable!()
        };
        let input = &params[0].1;
        let callback = &params[1].1;
        let Ty::Named(_, args) = output.as_ref() else {
            unreachable!()
        };
        let values = Ty::list(args[1].clone());
        let pair = Ty::pair(values.clone(), Ty::Int);
        let indexed = Ty::named("Indexed", vec![args[2].clone()]);
        let failure = Ty::option(indexed.clone());
        let outcome = Ty::outcome(args[1].clone(), args[2].clone());
        let empty = self.constructed(&values, 0, None, span)?;
        let initial_count = self.pair_value(&values, &Ty::Int, empty, integer(0, span), span)?;
        let initial = self.pair_value(input, &pair, name("_arg0", span), initial_count, span)?;
        let remaining = field(name("_state", span), "left", span);
        let progress = field(name("_state", span), "right", span);
        let accumulated = field(progress.clone(), "left", span);
        let count = field(progress, "right", span);
        let reverse_sig = Ty::Function(
            vec![
                ("input".into(), values.clone()),
                ("onto".into(), values.clone()),
            ],
            Box::new(values.clone()),
            0,
        );
        let reverse = self.helper("_reverse", &reverse_sig, span)?;
        let empty = self.constructed(&values, 0, None, span)?;
        let completed = call(
            &reverse,
            vec![
                ("input".into(), accumulated.clone()),
                ("onto".into(), empty),
            ],
            span,
        );
        let report_owner = self.type_name(output, span)?;
        let none = self.constructed(&failure, 1, None, span)?;
        let report = record(
            &report_owner,
            vec![
                ("completed".into(), completed.clone()),
                ("failure".into(), none),
                ("remaining".into(), remaining.clone()),
            ],
            span,
        );
        let dispatch = self.dispatch_name(callback, span)?;
        let called = call(
            &dispatch,
            vec![
                (callee_label(callback), name("_arg1", span)),
                ("item".into(), field(name("_link", span), "left", span)),
            ],
            span,
        );
        let linked =
            self.pair_value(&args[1], &values, name("_success", span), accumulated, span)?;
        let pushed = self.constructed(&values, 1, Some(linked), span)?;
        let count_next = binary(ast::Binary::Add, count.clone(), integer(1, span), span);
        let progress_next = self.pair_value(&values, &Ty::Int, pushed, count_next, span)?;
        let advance = self.pair_value(
            input,
            &pair,
            field(name("_link", span), "right", span),
            progress_next,
            span,
        )?;
        let index = self.index_value(count, false, span)?;
        let indexed_owner = self.type_name(&indexed, span)?;
        let indexed_value = record(
            &indexed_owner,
            vec![
                ("index".into(), index),
                ("value".into(), name("_failure", span)),
            ],
            span,
        );
        let some = self.constructed(&failure, 0, Some(indexed_value), span)?;
        let stopped = record(
            &report_owner,
            vec![
                ("completed".into(), completed),
                ("failure".into(), some),
                (
                    "remaining".into(),
                    field(name("_link", span), "right", span),
                ),
            ],
            span,
        );
        let (outcome_owner, perfect) = self.case_name(&outcome, 0, span)?;
        let (_, imperfect) = self.case_name(&outcome, 1, span)?;
        let process = match_expr(
            called,
            vec![
                case_arm(
                    &outcome_owner,
                    &perfect,
                    Some("_success".into()),
                    vec![next(advance, span)],
                    span,
                ),
                case_arm(
                    &outcome_owner,
                    &imperfect,
                    Some("_failure".into()),
                    vec![finish(stopped, span)],
                    span,
                ),
            ],
            span,
        );
        let (list_owner, empty) = self.case_name(input, 0, span)?;
        let (_, cons) = self.case_name(input, 1, span)?;
        let step = match_expr(
            remaining,
            vec![
                case_arm(&list_owner, &empty, None, vec![finish(report, span)], span),
                case_arm(
                    &list_owner,
                    &cons,
                    Some("_link".into()),
                    vec![ast::Statement::Match(process)],
                    span,
                ),
            ],
            span,
        );
        Ok(vec![return_stmt(repeat(
            initial,
            vec![ast::Statement::Match(step)],
            span,
        ))])
    }
}
