//! Path-sensitive consumption of values carrying operation outcomes.
use super::*;
mod expressions;
mod statements;
use expressions::expression;
use statements::statements;
use std::rc::Rc;
#[derive(Clone)]
struct PendingValue {
    binding: Binding,
    exit_origin: Option<Span>,
}
type Pending = BTreeMap<usize, PendingValue>;
type Flow = BTreeMap<Exit, Pending>;
fn merge(into: &mut Flow, exit: Exit, state: Pending) {
    into.entry(exit).or_default().extend(state);
}
fn merge_flows(into: &mut Flow, other: Flow) {
    for (exit, state) in other {
        merge(into, exit, state);
    }
}
fn start(state: Pending) -> Flow {
    BTreeMap::from([(Exit::Local, state)])
}
fn outcome(checker: &Checker<'_>, ty: &Ty) -> bool {
    matches!(
        checker.solver.outer_name(ty),
        Some("Outcome" | "Assessment")
    )
}
fn introduce(checker: &Checker<'_>, state: &mut Pending, binding: &Binding) {
    if outcome(checker, &binding.ty) {
        state.insert(
            binding.id,
            PendingValue {
                binding: binding.clone(),
                exit_origin: None,
            },
        );
    }
}
fn error(checker: &Checker<'_>, pending: &PendingValue, exit: Exit) -> Diagnostic {
    let binding = &pending.binding;
    let ty = checker
        .solver
        .resolve_checked(&binding.ty, binding.span)
        .unwrap_or_else(|_| binding.ty.clone());
    control_diagnostics::unconsumed(
        checker.presentation_context(),
        binding,
        &ty,
        exit,
        pending.exit_origin,
    )
}
fn leaving(mut state: Pending, span: Span) -> Pending {
    for value in state.values_mut() {
        value.exit_origin = Some(span);
    }
    state
}
fn check_owned(
    checker: &Checker<'_>,
    flow: &Flow,
    owned: &BTreeSet<usize>,
) -> Result<(), Diagnostic> {
    for (exit, state) in flow {
        if let Some(pending) = state.values().find(|b| owned.contains(&b.binding.id)) {
            return Err(error(checker, pending, *exit));
        }
    }
    Ok(())
}
fn continuation(checker: &Checker<'_>, flow: Flow, value: &Expr) -> Result<Flow, Diagnostic> {
    let mut output = Flow::new();
    for (exit, state) in flow {
        if exit == Exit::Local {
            merge_flows(&mut output, expression(checker, value, state)?);
        } else {
            merge(&mut output, exit, state);
        }
    }
    Ok(output)
}
fn target_value(
    checker: &Checker<'_>,
    target: &Target,
    state: Pending,
) -> Result<Flow, Diagnostic> {
    match target {
        Target::Local(value) => expression(checker, value, state),
        _ => Ok(start(state)),
    }
}
fn expressions<'a>(
    checker: &Checker<'_>,
    values: impl IntoIterator<Item = &'a Expr>,
    state: Pending,
) -> Result<Flow, Diagnostic> {
    let mut flow = start(state);
    for value in values {
        flow = continuation(checker, flow, value)?;
    }
    Ok(flow)
}
fn pattern_bindings(pattern: &Pattern) -> Vec<&Binding> {
    pattern.bindings()
}
// Each key is a disjoint set of values that all top-level arm patterns treat
// alike. Pending states are shared until guard execution produces a new state.
type Alternatives = BTreeMap<String, Rc<Pending>>;

pub(super) fn pattern_key(pattern: &Pattern) -> Result<Option<String>, Diagnostic> {
    Ok(match pattern {
        Pattern::Any(_) | Pattern::Bind(_) | Pattern::Fields(..) | Pattern::Pair { .. } => None,
        Pattern::Case { case, .. } => Some(format!("case:{case}")),
        Pattern::Cons { .. } => Some("case:1".into()),
        Pattern::Literal(value) => Some(super::check::literal_pattern_key(value)?),
    })
}

pub(super) fn match_classes(
    checker: &Checker<'_>,
    subject: &Expr,
    arms: &[Arm],
) -> Result<Vec<String>, Diagnostic> {
    let ty = checker.solver.resolve_checked(&subject.ty, subject.span)?;
    match &ty {
        Ty::Bool => return Ok(vec!["bool:false".into(), "bool:true".into()]),
        Ty::Unit => return Ok(vec!["unit".into()]),
        Ty::Named(name, _)
            if matches!(
                name.as_str(),
                "Option" | "Outcome" | "List" | "ArithmeticIssue" | "RangeIssue"
            ) || tree::cases(name).is_some()
                || rava_core::resources::shape(name).is_some_and(|s| s.kind == "variant")
                || matches!(
                    checker.declarations.get(name),
                    Some(Declaration::Variant(_))
                ) =>
        {
            return Ok((0..checker.cases(&ty, subject.span)?.len())
                .map(|index| format!("case:{index}"))
                .collect());
        }
        _ => {}
    }
    let mut classes = BTreeSet::from(["other".to_owned()]);
    for arm in arms {
        if let Some(key) = pattern_key(&arm.pattern)? {
            classes.insert(key);
        }
    }
    Ok(classes.into_iter().collect())
}

fn selected_pending(available: &Alternatives, selected: &[String]) -> Pending {
    let mut pending = Pending::new();
    let mut seen = BTreeSet::new();
    for key in selected {
        let state = &available[key];
        if seen.insert(Rc::as_ptr(state)) {
            pending.extend(state.iter().map(|(id, binding)| (*id, binding.clone())));
        }
    }
    pending
}

pub(super) fn check(checker: &Checker<'_>, function: &Function) -> Result<(), Diagnostic> {
    let mut pending = Pending::new();
    let mut owned = BTreeSet::new();
    let constants: BTreeSet<usize> = checker.globals.values().map(|b| b.id).collect();
    for binding in function.parameters.iter().map(|p| &p.binding).chain(
        function
            .captures
            .iter()
            .filter(|b| !constants.contains(&b.id)),
    ) {
        introduce(checker, &mut pending, binding);
        owned.insert(binding.id);
    }
    let result = statements(checker, &function.body, pending, &owned)?;
    for (exit, values) in &result {
        if let Some(binding) = values.values().next() {
            return Err(error(checker, binding, *exit));
        }
    }
    Ok(())
}
