use super::*;

enum Node<'a> {
    Expr(&'a ast::Expr),
    Statement(&'a ast::Statement),
    Function(&'a ast::Function),
}
/// Borrow the existing linked syntax. Every visited node consumes query work.
pub(super) fn find<'a>(
    module: &'a ast::Module,
    callee: Span,
    solver: &mut Solver,
) -> Option<(&'a str, &'a [ast::Argument])> {
    let mut pending = Vec::new();
    macro_rules! push {
        ($value:expr) => {{
            solver.reserve_trial(1, callee).ok()?;
            pending.push($value);
        }};
    }
    macro_rules! extend {
        ($values:expr) => {{
            let values = $values;
            solver.reserve_trial(values.size_hint().1?, callee).ok()?;
            pending.extend(values);
        }};
    }

    for function in &module.functions {
        solver.reserve_trial(1, callee).ok()?;
        if contains(function.span, callee) {
            push!(Node::Function(function));
        }
    }
    for statement in &module.constants {
        push!(Node::Statement(statement));
    }
    for rule in &module.rules {
        if let ast::RuleBody::Predicate { expression, .. } = &rule.body {
            push!(Node::Expr(expression));
        }
    }
    while let Some(node) = pending.pop() {
        solver.reserve_trial(1, callee).ok()?;
        match node {
            Node::Function(f) => extend!(f.statements.iter().rev().map(Node::Statement)),
            Node::Statement(s) => match s {
                ast::Statement::Let { value, .. }
                | ast::Statement::Return(value)
                | ast::Statement::Yield(value)
                | ast::Statement::Perform(value)
                | ast::Statement::Match(value)
                | ast::Statement::CoreExit { value, .. } => push!(Node::Expr(value)),
                ast::Statement::ForEach(f) => {
                    push!(Node::Expr(&f.input));
                    extend!(f.statements.iter().rev().map(Node::Statement));
                }
                ast::Statement::LoopExit { value, .. } => {
                    extend!(value.iter().map(Node::Expr))
                }
                ast::Statement::CoreTrap(_) => {}
            },
            Node::Expr(e) => {
                if !contains(e.span, callee) {
                    continue;
                }
                match &e.kind {
                    ast::ExprKind::Call {
                        name,
                        name_span,
                        arguments,
                    } => {
                        if **name_span == callee {
                            return Some((name, arguments));
                        }
                        extend!(arguments.iter().rev().map(|a| Node::Expr(&a.value)));
                    }
                    ast::ExprKind::Lambda(f) => push!(Node::Function(f)),
                    ast::ExprKind::List(v) => extend!(v.iter().rev().map(Node::Expr)),
                    ast::ExprKind::Pair(a, b) | ast::ExprKind::Binary(_, a, b) => {
                        push!(Node::Expr(b));
                        push!(Node::Expr(a));
                    }
                    ast::ExprKind::Propagate(e) | ast::ExprKind::Unary(_, e) => {
                        push!(Node::Expr(e))
                    }
                    ast::ExprKind::Extract(e) => {
                        push!(Node::Expr(&e.input));
                        extend!(e.index.iter().map(Node::Expr));
                    }
                    ast::ExprKind::CoreBlock { statements, result } => {
                        push!(Node::Expr(result));
                        extend!(statements.iter().rev().map(Node::Statement));
                    }
                    ast::ExprKind::CoreList(e) => {
                        extend!(e.elements.iter().rev().map(Node::Expr));
                    }
                    ast::ExprKind::Intrinsic(e) => {
                        extend!(e.arguments.iter().rev().map(Node::Expr))
                    }
                    ast::ExprKind::Constructor(e) => {
                        extend!(e.payload.iter().map(Node::Expr))
                    }
                    ast::ExprKind::Record(e) => {
                        extend!(e.fields.iter().rev().map(|a| Node::Expr(&a.value)))
                    }
                    ast::ExprKind::Projection(e) => push!(Node::Expr(&e.value)),
                    ast::ExprKind::Repeat(e) => {
                        push!(Node::Expr(&e.initial));
                        extend!(e.statements.iter().rev().map(Node::Statement));
                    }
                    ast::ExprKind::Match { subject, arms } => {
                        push!(Node::Expr(subject));
                        for arm in arms {
                            extend!(arm.guard.iter().map(Node::Expr));
                            extend!(arm.statements.iter().rev().map(Node::Statement));
                        }
                    }
                    ast::ExprKind::Pipeline {
                        initial,
                        stages,
                        result,
                    } => {
                        push!(Node::Expr(result));
                        extend!(stages.iter().rev().map(Node::Expr));
                        push!(Node::Expr(initial));
                    }
                    ast::ExprKind::Conditional { condition, yes, no } => {
                        push!(Node::Expr(no));
                        push!(Node::Expr(yes));
                        push!(Node::Expr(condition));
                    }
                    ast::ExprKind::Narrative(n) => match n.as_ref() {
                        ast::NarrativeExpr::Text(_) => {}
                        ast::NarrativeExpr::Set { values, .. }
                        | ast::NarrativeExpr::Check { value: values, .. } => {
                            push!(Node::Expr(values))
                        }
                        ast::NarrativeExpr::Dictionary { entries, .. } => {
                            for (k, v) in entries {
                                push!(Node::Expr(k));
                                push!(Node::Expr(v));
                            }
                        }
                        ast::NarrativeExpr::ExtractValue { key, input } => {
                            push!(Node::Expr(key));
                            push!(Node::Expr(input));
                        }
                        ast::NarrativeExpr::ExtractPath { input, .. } => {
                            push!(Node::Expr(input))
                        }
                        ast::NarrativeExpr::Quantifier(q) => {
                            push!(Node::Expr(&q.input));
                            push!(Node::Expr(&q.predicate));
                            if let ast::QuantifierMode::Count(_, e) = &q.mode {
                                push!(Node::Expr(e));
                            }
                        }
                        ast::NarrativeExpr::Query(q) => {
                            push!(Node::Expr(&q.input));
                            for stage in &q.stages {
                                match stage {
                                    ast::QueryStage::Filter(e)
                                    | ast::QueryStage::Map(e, _)
                                    | ast::QueryStage::Group(e, _)
                                    | ast::QueryStage::Sort(e, _)
                                    | ast::QueryStage::Take(e)
                                    | ast::QueryStage::Unique(e) => push!(Node::Expr(e)),
                                    ast::QueryStage::Join {
                                        right, condition, ..
                                    } => {
                                        push!(Node::Expr(right));
                                        push!(Node::Expr(condition));
                                    }
                                    ast::QueryStage::Aggregate(_, e, _) => {
                                        extend!(e.iter().map(Node::Expr))
                                    }
                                }
                            }
                        }
                    },
                    ast::ExprKind::Missing(_)
                    | ast::ExprKind::Deferred(_)
                    | ast::ExprKind::FunctionRef { .. }
                    | ast::ExprKind::String(_)
                    | ast::ExprKind::Integer(_)
                    | ast::ExprKind::Number(_)
                    | ast::ExprKind::Bool(_)
                    | ast::ExprKind::Unit
                    | ast::ExprKind::Name(_) => {}
                }
            }
        }
    }
    None
}
