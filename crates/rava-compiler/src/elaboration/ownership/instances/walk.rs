use super::*;
use crate::metadata::admission::Allocation;
use std::sync::Arc;

pub(super) type Frame<'a> = (
    [&'a Expr; 4],
    &'a [Statement],
    &'a Statement,
    &'a Target,
    [&'a Binding; 4],
    &'a Pattern,
    std::slice::Iter<'a, Statement>,
    std::slice::Iter<'a, Arm>,
    [usize; 8],
    Span,
    Result<(), Diagnostic>,
);
pub(super) fn body<'a>(
    f: &'a Function,
    ledger: &Ledger,
    b: &mut dyn FnMut(&'a Binding) -> Result<(), Diagnostic>,
    t: &mut dyn FnMut(&'a Ty, Span) -> Result<(), Diagnostic>,
    call: &mut dyn FnMut(&'a Target, Span) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    for parameter in &f.parameters {
        ledger.step(3, parameter.binding.span)?;
        b(&parameter.binding)?;
        t(&parameter.binding.ty, parameter.binding.span)?;
    }
    for capture in &f.captures {
        ledger.step(3, capture.span)?;
        b(capture)?;
        t(&capture.ty, capture.span)?;
    }
    statements(&f.body, ledger, b, t, call, 0)
}
fn guard(ledger: &Ledger, at: Span, depth: usize) -> Result<(), Diagnostic> {
    ledger.step(3, at)?;
    if depth >= rava_syntax::MAX_DEPTH {
        return Err(type_diagnostics::limit(
            "affine body levels",
            rava_syntax::MAX_DEPTH - 1,
            depth,
            "R052",
            at,
        ));
    }
    Ok(())
}
fn bind<'a>(
    value: &'a Binding,
    b: &mut dyn FnMut(&'a Binding) -> Result<(), Diagnostic>,
    t: &mut dyn FnMut(&'a Ty, Span) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    b(value)?;
    t(&value.ty, value.span)
}
fn target<'a>(
    value: &'a Target,
    span: Span,
    ledger: &Ledger,
    b: &mut dyn FnMut(&'a Binding) -> Result<(), Diagnostic>,
    t: &mut dyn FnMut(&'a Ty, Span) -> Result<(), Diagnostic>,
    call: &mut dyn FnMut(&'a Target, Span) -> Result<(), Diagnostic>,
    depth: usize,
) -> Result<(), Diagnostic> {
    guard(ledger, span, depth)?;
    call(value, span)?;
    match value {
        Target::Named(_, args) => {
            for arg in args {
                ledger.step(2, span)?;
                t(arg, span)?;
            }
        }
        Target::Local(value) => expr(value, ledger, b, t, call, depth + 1)?,
        Target::Primitive(_, sig) | Target::Standard(_, sig) | Target::Adapter(_, sig) => {
            for (_, ty) in &sig.parameters {
                ledger.step(2, span)?;
                t(ty, span)?;
            }
            t(&sig.result, span)?;
        }
    }
    Ok(())
}
fn expr<'a>(
    value: &'a Expr,
    ledger: &Ledger,
    b: &mut dyn FnMut(&'a Binding) -> Result<(), Diagnostic>,
    t: &mut dyn FnMut(&'a Ty, Span) -> Result<(), Diagnostic>,
    call: &mut dyn FnMut(&'a Target, Span) -> Result<(), Diagnostic>,
    depth: usize,
) -> Result<(), Diagnostic> {
    guard(ledger, value.span, depth)?;
    t(&value.ty, value.span)?;
    match &value.kind {
        Kind::Binding(value) => bind(value, b, t)?,
        Kind::Construct { payload, .. } => {
            if let Some(value) = payload {
                expr(value, ledger, b, t, call, depth + 1)?;
            }
        }
        Kind::Record(fields) => {
            for (_, value) in fields {
                expr(value, ledger, b, t, call, depth + 1)?;
            }
        }
        Kind::List(values) => {
            for value in values {
                expr(value, ledger, b, t, call, depth + 1)?;
            }
        }
        Kind::Pair(a, z) | Kind::Binary(_, a, z) => {
            expr(a, ledger, b, t, call, depth + 1)?;
            expr(z, ledger, b, t, call, depth + 1)?;
        }
        Kind::Unary(_, value)
        | Kind::Project(value, ..)
        | Kind::Coerce(value)
        | Kind::Propagate(value, _) => expr(value, ledger, b, t, call, depth + 1)?,
        Kind::Call {
            target: callee,
            arguments,
        } => {
            target(callee, value.span, ledger, b, t, call, depth + 1)?;
            for (_, value) in arguments {
                expr(value, ledger, b, t, call, depth + 1)?;
            }
        }
        Kind::Function {
            target: callee,
            captures,
        } => {
            target(callee, value.span, ledger, b, t, call, depth + 1)?;
            for value in captures {
                bind(value, b, t)?;
            }
        }
        Kind::Conditional(a, z, d) => {
            expr(a, ledger, b, t, call, depth + 1)?;
            expr(z, ledger, b, t, call, depth + 1)?;
            expr(d, ledger, b, t, call, depth + 1)?;
        }
        Kind::Match { subject, arms, .. } => {
            expr(subject, ledger, b, t, call, depth + 1)?;
            for arm in arms {
                ledger.step(3, arm.span)?;
                for value in arm.pattern.bindings() {
                    bind(value, b, t)?;
                }
                if let Some(guard) = &arm.guard {
                    expr(guard, ledger, b, t, call, depth + 1)?;
                }
                statements(&arm.body, ledger, b, t, call, depth + 1)?;
            }
        }
        Kind::Pipeline {
            initial,
            stages,
            subject,
            result,
        } => {
            expr(initial, ledger, b, t, call, depth + 1)?;
            for (binding, value) in stages {
                bind(binding, b, t)?;
                expr(value, ledger, b, t, call, depth + 1)?;
            }
            bind(subject, b, t)?;
            expr(result, ledger, b, t, call, depth + 1)?;
        }
        Kind::Repeat {
            state,
            initial,
            body,
            ..
        } => {
            bind(state, b, t)?;
            expr(initial, ledger, b, t, call, depth + 1)?;
            statements(body, ledger, b, t, call, depth + 1)?;
        }
        Kind::Extract(value, index) => {
            expr(value, ledger, b, t, call, depth + 1)?;
            if let Some(index) = index {
                expr(index, ledger, b, t, call, depth + 1)?;
            }
        }
        Kind::Missing(_) | Kind::Literal(_) => {}
    }
    Ok(())
}
fn statements<'a>(
    values: &'a [Statement],
    ledger: &Ledger,
    b: &mut dyn FnMut(&'a Binding) -> Result<(), Diagnostic>,
    t: &mut dyn FnMut(&'a Ty, Span) -> Result<(), Diagnostic>,
    call: &mut dyn FnMut(&'a Target, Span) -> Result<(), Diagnostic>,
    depth: usize,
) -> Result<(), Diagnostic> {
    for value in values {
        guard(ledger, body_span(value), depth)?;
        match value {
            Statement::Let(binding, value) => {
                bind(binding, b, t)?;
                expr(value, ledger, b, t, call, depth + 1)?;
            }
            Statement::Return(value) | Statement::Yield(value, _) | Statement::Perform(value) => {
                expr(value, ledger, b, t, call, depth + 1)?
            }
            Statement::Exit { value, .. } => {
                if let Some(value) = value {
                    expr(value, ledger, b, t, call, depth + 1)?;
                }
            }
            Statement::ForEach {
                item,
                index,
                input,
                body,
                ..
            } => {
                bind(item, b, t)?;
                if let Some((index, _)) = index {
                    bind(index, b, t)?;
                }
                expr(input, ledger, b, t, call, depth + 1)?;
                statements(body, ledger, b, t, call, depth + 1)?;
            }
        }
    }
    Ok(())
}
pub(super) fn state_envelope(
    c: &Context<'_, '_, '_>,
    f: &Function,
    ledger: &Ledger,
) -> Result<usize, Diagnostic> {
    let mut bindings = 0usize;
    let mut paths_count = 0usize;
    let mut path_bytes = 0usize;
    let mut path_trees = 0usize;
    let mut owners = 0usize;
    let mut type_bytes = 0usize;
    let mut longest_operation = 128usize;
    body(
        f,
        ledger,
        &mut |binding| {
            let paths = paths(c, &binding.ty, binding.span)?;
            bindings = bindings.saturating_add(1);
            paths_count = paths_count.saturating_add(paths.len());
            path_trees = path_trees.saturating_add(tree::<String, ()>(paths.len()));
            path_bytes = path_bytes.saturating_add(paths.iter().map(String::len).sum::<usize>());
            owners = owners
                .saturating_add(size_of::<Binding>() + 2 * size_of::<usize>() + binding.name.len());
            Ok(())
        },
        &mut |ty, span| {
            let _resolution = c.admit_resolution(ty, span)?;
            let cost = c
                .solver
                .resolution_cost(ty, ledger.remaining() / 32)
                .ok_or_else(|| {
                    invalid(
                        span,
                        "An affine state type keeps its finite admitted source tree.",
                    )
                })?;
            ledger.step(cost, span)?;
            type_bytes = type_bytes.saturating_add(cost.saturating_mul(32));
            Ok(())
        },
        &mut |target, span| {
            let (text, labels) = match target {
                Target::Named(id, _) => {
                    let callable =
                        checked_rows::CheckedRowView::new(c.checker).callable(*id, span)?;
                    (
                        c.callable_name(*id).unwrap_or("transfer ownership"),
                        callable.signature.parameters.as_slice(),
                    )
                }
                Target::Primitive(name, sig) => (name.as_str(), sig.parameters.as_slice()),
                Target::Standard(_, sig) | Target::Adapter(_, sig) => {
                    (sig.origins.name.as_str(), sig.parameters.as_slice())
                }
                Target::Local(_) => ("transfer ownership", &[][..]),
            };
            ledger.step(text.len() + 3, span)?;
            let mut length = text.len() + 2;
            for (label, _) in labels {
                ledger.step(label.len() + 3, span)?;
                length = length.saturating_add(label.len() + 3);
            }
            longest_operation = longest_operation.max(length);
            Ok(())
        },
    )?;
    // Each ticket covers its immutable owners, complete possible path inventory,
    // compact keys, transfer evidence and simultaneous sequence/expression Vecs.
    // Tree bounds include root/sparse-node occupancy; evidence capacities are
    // four even though only two conditions and four transfer origins survive.
    let live = tree::<usize, BTreeSet<String>>(bindings)
        .saturating_add(path_trees)
        .saturating_add(path_bytes);
    let known = tree::<usize, ()>(bindings);
    let transfers = tree::<(usize, String), Vec<Transfer>>(paths_count)
        .saturating_add(path_bytes)
        .saturating_add(paths_count.saturating_mul(
            4 * (size_of::<Transfer>() + longest_operation + 4 * (size_of::<Condition>() + 128)),
        ));
    let controls = (rava_syntax::MAX_DEPTH + 1).saturating_mul(
        16 * size_of::<(Exit, State)>() + 4 * (size_of::<Condition>() + 128) + longest_operation,
    );
    // Ownership evidence has at most four origins, each with two conditions,
    // eight displayed paths, and fixed requirement/control/help text. Dynamic
    // path, name and operation bytes come from the complete inventory above.
    // Rendering substituted actual text additionally holds its own receipt.
    let evidence = size_of::<Diagnostic>()
        + size_of::<rava_source::diagnostic::Explanation>()
        + 16 * size_of::<rava_source::diagnostic::Fact>()
        + 16 * size_of::<rava_source::Label>()
        + 16 * size_of::<(usize, usize)>()
        + 16 * size_of::<String>()
        + 16 * (512 + longest_operation + path_bytes + owners);
    Ok(size_of::<State>()
        + 3 * live
        + 3 * known
        + tree::<usize, Arc<Binding>>(bindings)
        + owners
        + type_bytes
        + transfers
        + controls
        + evidence)
}
