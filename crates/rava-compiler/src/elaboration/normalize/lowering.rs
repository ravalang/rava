//! Narrow generated helper identities and source-owned optional projections.
use super::*;

pub(super) fn targets(body: &[ast::Statement]) -> Result<Vec<String>, Diagnostic> {
    enum Node<'a> {
        Statement(&'a ast::Statement),
        Expression(&'a ast::Expr),
    }
    let mut pending: Vec<_> = body.iter().rev().map(Node::Statement).collect();
    let mut found = BTreeSet::new();
    while let Some(node) = pending.pop() {
        match node {
            Node::Statement(statement) => match statement {
                ast::Statement::Let { value, .. }
                | ast::Statement::Return(value)
                | ast::Statement::Yield(value)
                | ast::Statement::Perform(value)
                | ast::Statement::Match(value)
                | ast::Statement::CoreExit { value, .. } => pending.push(Node::Expression(value)),
                ast::Statement::LoopExit { value, .. } => {
                    pending.extend(value.iter().map(Node::Expression))
                }
                ast::Statement::CoreTrap(_) => {}
                ast::Statement::ForEach(each) => {
                    pending.push(Node::Expression(&each.input));
                    pending.extend(each.statements.iter().rev().map(Node::Statement));
                }
            },
            Node::Expression(expression) => match &expression.kind {
                ast::ExprKind::Call {
                    name, arguments, ..
                } => {
                    if !matches!(name.as_str(), "as number" | "concatenate") {
                        found.insert(name.clone());
                    }
                    pending.extend(arguments.iter().rev().map(|a| Node::Expression(&a.value)));
                }
                ast::ExprKind::Intrinsic(value) => {
                    if let ast::Intrinsic::Tasks { dispatcher, .. }
                    | ast::Intrinsic::HttpServe { dispatcher }
                    | ast::Intrinsic::Workers { dispatcher } = &value.operation
                    {
                        found.insert(dispatcher.clone());
                    }
                    pending.extend(value.arguments.iter().rev().map(Node::Expression));
                }
                ast::ExprKind::CoreBlock { statements, result } => {
                    pending.push(Node::Expression(result));
                    pending.extend(statements.iter().rev().map(Node::Statement));
                }
                ast::ExprKind::CoreList(value) => {
                    pending.extend(value.elements.iter().rev().map(Node::Expression))
                }
                ast::ExprKind::Constructor(value) => {
                    pending.extend(value.payload.iter().map(Node::Expression))
                }
                ast::ExprKind::Record(value) => pending.extend(
                    value
                        .fields
                        .iter()
                        .rev()
                        .map(|f| Node::Expression(&f.value)),
                ),
                ast::ExprKind::Projection(value) => pending.push(Node::Expression(&value.value)),
                ast::ExprKind::Repeat(value) => {
                    pending.extend(value.statements.iter().rev().map(Node::Statement));
                    pending.push(Node::Expression(&value.initial));
                }
                ast::ExprKind::Match { subject, arms } => {
                    for arm in arms.iter().rev() {
                        pending.extend(arm.statements.iter().rev().map(Node::Statement));
                        pending.extend(arm.guard.iter().map(Node::Expression));
                        if let ast::PatternKind::Literal(value) = &arm.pattern.kind {
                            pending.push(Node::Expression(value));
                        }
                    }
                    pending.push(Node::Expression(subject));
                }
                ast::ExprKind::Unary(_, value) => pending.push(Node::Expression(value)),
                ast::ExprKind::Binary(_, left, right) => {
                    pending.push(Node::Expression(right));
                    pending.push(Node::Expression(left));
                }
                ast::ExprKind::Conditional { condition, yes, no } => {
                    pending.extend([
                        Node::Expression(no),
                        Node::Expression(yes),
                        Node::Expression(condition),
                    ]);
                }
                ast::ExprKind::String(_)
                | ast::ExprKind::Integer(_)
                | ast::ExprKind::Number(_)
                | ast::ExprKind::Bool(_)
                | ast::ExprKind::Unit
                | ast::ExprKind::Name(_) => {}
                _ => {
                    return Err(crate::failures::internal(
                        crate::failures::Check::NativePreludeOperation,
                        "R016",
                        expression.span,
                    ));
                }
            },
        }
    }
    Ok(found.into_iter().collect())
}

impl Normalizer<'_, '_> {
    pub(super) fn index_value(
        &mut self,
        value: ast::Expr,
        position: bool,
        span: Span,
    ) -> Result<ast::Expr, Diagnostic> {
        let nat = Ty::named("Nat", vec![]);
        let index = Ty::named("Index", vec![]);
        let natural = self.helper(
            "_nat_literal",
            &Ty::Function(vec![("value".into(), Ty::Int)], Box::new(nat.clone()), 0),
            span,
        )?;
        let constructor = self.helper(
            "index",
            &Ty::Function(vec![("from".into(), nat)], Box::new(index.clone()), 0),
            span,
        )?;
        let natural = call(&natural, vec![("value".into(), value)], span);
        let value = call(&constructor, vec![("from".into(), natural)], span);
        if position {
            let convert = self.helper(
                "as position",
                &Ty::Function(
                    vec![("from".into(), index)],
                    Box::new(Ty::named("Position", vec![])),
                    0,
                ),
                span,
            )?;
            Ok(call(&convert, vec![("from".into(), value)], span))
        } else {
            Ok(value)
        }
    }

    pub(super) fn path_expression(
        &mut self,
        path: &str,
        input_type: Ty,
        input: ast::Expr,
        output: &Ty,
        span: Span,
    ) -> Result<ast::Expr, Diagnostic> {
        // Build the access chain first, then nest present continuations from the end.
        // Each subject is consumed once and absent yields locally at every depth.
        let mut ty = input_type;
        let mut value = input;
        let mut frames = Vec::new();
        for member in path.split('.').map(Some).chain([None]) {
            while let Ty::Named(owner, arguments) = &ty {
                if owner != "Option" {
                    break;
                }
                let inner = arguments[0].clone();
                let (owner, present) = self.case_name(&ty, 0, span)?;
                let (_, absent) = self.case_name(&ty, 1, span)?;
                let binding = self.temp();
                frames.push((value, owner, present, absent, binding.clone()));
                value = name(binding, span);
                ty = inner;
            }
            if let Some(member) = member {
                ty = self
                    .checker
                    .fields(&ty, span)?
                    .into_iter()
                    .find(|(name, _, _)| name == member)
                    .expect("checked optional projection")
                    .1;
                value = field(value, member, span);
            }
        }
        let mut result = self.constructed(output, 0, Some(value), span)?;
        for (subject, owner, present, absent, binding) in frames.into_iter().rev() {
            let missing = self.constructed(output, 1, None, span)?;
            result = match_expr(
                subject,
                vec![
                    case_arm(
                        &owner,
                        &present,
                        Some(binding),
                        vec![ast::Statement::Yield(result)],
                        span,
                    ),
                    case_arm(
                        &owner,
                        &absent,
                        None,
                        vec![ast::Statement::Yield(missing)],
                        span,
                    ),
                ],
                span,
            );
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    #[test]
    fn dispatcher_and_capture_sites_share_the_specialization_bound() {
        let source = SourceStore::default()
            .add("bounds", b"", SourceLimit::default())
            .unwrap();
        let span = source.span(0..0).unwrap();
        let module = ast::Module::default();
        let checker = Checker::new(&module).unwrap();
        let signature = Ty::Function(vec![("value".into(), Ty::Int)], Box::new(Ty::Int), 0);
        let nested = Ty::Function(vec![("value".into(), Ty::Bool)], Box::new(Ty::Bool), 0);
        let mut normalizer = Normalizer::new(&checker);
        for i in 0..MAX_SPECIALIZATIONS - 1 {
            normalizer
                .helper_names
                .insert((format!("reserved{i}"), Ty::Int), format!("helper{i}"));
        }
        normalizer.type_name(&signature, span).unwrap();
        assert_eq!(normalizer.specialization_count(), MAX_SPECIALIZATIONS);
        assert_eq!(
            normalizer.type_name(&nested, span).unwrap_err().code,
            "E_LIMIT"
        );
        let mut normalizer = Normalizer::new(&checker);
        for i in 0..MAX_SPECIALIZATIONS - 2 {
            normalizer
                .helper_names
                .insert((format!("reserved{i}"), Ty::Int), format!("helper{i}"));
        }
        let result = normalizer.add_site(
            &signature,
            "site".into(),
            SiteTarget::Function("target".into()),
            vec![(nested, name("captured", span))],
            span,
        );
        assert_eq!(result.unwrap_err().code, "E_LIMIT");
        assert_eq!(normalizer.specialization_count(), MAX_SPECIALIZATIONS);
        assert!(normalizer.dispatches[&signature].sites.is_empty());
    }
}
