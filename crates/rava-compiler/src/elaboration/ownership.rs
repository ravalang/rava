//! Ownership paths for affine stream values, including aggregate projections and exits.
use super::ownership_diagnostics::{self as explain, Condition, Transfer};
use super::*;
use rava_source::diagnostic::{OwnershipAction, Reason};
mod context;
mod expressions;
mod instances;
use context::{Actual, Context, Specialization};
use instances::Paths;
pub(super) use instances::check_imported_instances;
mod statements;
use expressions::expr;
use statements::statements;
#[derive(Debug, Default)]
struct State {
    live: BTreeMap<usize, BTreeSet<String>>,
    known: BTreeSet<usize>,
    owners: BTreeMap<usize, std::sync::Arc<Binding>>,
    transfers: BTreeMap<(usize, String), Vec<Transfer>>,
    conditions: Vec<Condition>,
    reachable: Vec<Condition>,
    operation: Option<(Span, String, OwnershipAction)>,
    exit: Option<(Span, &'static str)>,
    _receipt: Option<instances::Receipt>,
}
// Evidence does not change flow equivalence or the ownership acceptance decision.
impl PartialEq for State {
    fn eq(&self, other: &Self) -> bool {
        self.live == other.live && self.known == other.known
    }
}
impl Eq for State {}
impl State {
    fn empty(c: &Context<'_, '_, '_>, at: Span) -> Result<Self, Diagnostic> {
        Ok(Self {
            _receipt: c.state_receipt(at)?,
            ..Self::default()
        })
    }
    fn copy(&self, c: &Context<'_, '_, '_>, at: Span) -> Result<Self, Diagnostic> {
        let receipt = c.state_receipt(at)?;
        self.copy_work(c, at)?;
        Ok(Self {
            _receipt: receipt,
            live: self.live.clone(),
            known: self.known.clone(),
            owners: self.owners.clone(),
            transfers: self.transfers.clone(),
            conditions: self.conditions.clone(),
            reachable: self.reachable.clone(),
            operation: self.operation.clone(),
            exit: self.exit,
        })
    }
    fn copy_work(&self, c: &Context<'_, '_, '_>, at: Span) -> Result<(), Diagnostic> {
        if c.specialization.is_none() {
            return Ok(());
        }
        c.step(
            8 + self.live.len() + self.known.len() + self.owners.len() + self.transfers.len(),
            at,
        )?;
        for paths in self.live.values() {
            for path in paths {
                c.step(path.len() + 3, at)?;
            }
        }
        for ((_, path), origins) in &self.transfers {
            c.step(path.len() + 3, at)?;
            for origin in origins {
                c.step(origin.operation.len() + 4, at)?;
                for condition in &origin.conditions {
                    c.step(condition.description.len() + 3, at)?;
                }
            }
        }
        for condition in self.conditions.iter().chain(&self.reachable) {
            c.step(condition.description.len() + 3, at)?;
        }
        if let Some((_, text, _)) = &self.operation {
            c.step(text.len() + 3, at)?;
        }
        Ok(())
    }
    fn comparison_units(&self, c: &Context<'_, '_, '_>, at: Span) -> Result<usize, Diagnostic> {
        if c.specialization.is_none() {
            return Ok(0);
        }
        c.step(4, at)?;
        let mut units = 8 + self.known.len() * 2 + self.live.len() * 4;
        for paths in self.live.values() {
            c.step(2, at)?;
            for path in paths {
                c.step(2, at)?;
                units = units.saturating_add(4 + 2 * path.len());
            }
        }
        Ok(units)
    }
    fn compare_work(
        &self,
        c: &Context<'_, '_, '_>,
        count: usize,
        at: Span,
    ) -> Result<(), Diagnostic> {
        let units = self.comparison_units(c, at)?;
        c.step(units.saturating_mul(count), at)
    }
    fn same_live(
        &self,
        c: &Context<'_, '_, '_>,
        other: &Self,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        self.compare_work(c, 1, at)?;
        Ok(self.live == other.live)
    }
    fn equivalent(
        &self,
        c: &Context<'_, '_, '_>,
        other: &Self,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        self.compare_work(c, 1, at)?;
        Ok(self == other)
    }
    fn merge_evidence(
        &mut self,
        c: &Context<'_, '_, '_>,
        other: State,
        at: Span,
    ) -> Result<(), Diagnostic> {
        other.copy_work(c, at)?;
        let owners = self.owners.len().saturating_add(other.owners.len());
        c.step(
            owners.saturating_mul(
                3 + crate::package::interface::admission::btree_comparisons(owners),
            ),
            at,
        )?;
        self.owners.extend(other.owners);
        for (path, origins) in other.transfers {
            let comparisons =
                crate::package::interface::admission::btree_comparisons(self.transfers.len());
            c.step(3 + comparisons.saturating_mul(4 + 2 * path.1.len()), at)?;
            let retained = self.transfers.entry(path).or_default();
            for origin in origins {
                let text = origin.operation.len()
                    + origin
                        .conditions
                        .iter()
                        .map(|c| c.description.len() + 4)
                        .sum::<usize>();
                c.step(4 * (16 + 2 * text), at)?;
                if retained.len() < 4 && !retained.contains(&origin) {
                    retained.push(origin);
                }
            }
        }
        Ok(())
    }
    fn branch(&mut self, span: Span, description: &str) {
        let condition = Condition {
            span,
            description: description.into(),
        };
        if self.conditions.len() < 2 {
            self.conditions.push(condition.clone());
        }
        if self.reachable.len() < 2 {
            self.reachable.push(condition);
        }
    }
}
type Flow = Vec<(Exit, State)>;
fn parts(
    checker: &Context<'_, '_, '_>,
    ty: &Ty,
    span: Span,
    seen: &mut BTreeSet<Ty>,
    depth: usize,
) -> Result<Paths, Diagnostic> {
    if checker.specialization.is_some() {
        return instances::paths(checker, ty, span);
    }
    if depth > 128 {
        return Err(type_diagnostics::limit(
            "ownership type levels",
            128,
            depth,
            "R052",
            span,
        ));
    }
    checker.step(3, span)?;
    let ty = checker.solver.resolve_checked(ty, span)?;
    if !seen.insert(ty.clone()) {
        return Ok(Paths::ordinary(BTreeSet::new()));
    }
    let mut result = BTreeSet::new();
    if let Ty::Named(name, args) = &ty {
        if name == "Stream" || checker.standard_intrinsics.registered_affine(name) {
            result.insert(String::new());
        } else if ["Option", "Outcome", "List"].contains(&name.as_str()) {
            for t in args {
                if !parts(checker, t, span, seen, depth + 1)?.is_empty() {
                    result.insert(String::new());
                }
            }
        } else if name != "Cell"
            && rava_core::resources::shape(name).is_none_or(|s| s.kind != "opaque")
        {
            if let Ok(fields) = checker.fields(&ty, span) {
                for (name, t, _) in fields {
                    for p in parts(checker, &t, span, &mut seen.clone(), depth + 1)? {
                        result.insert(if p.is_empty() {
                            name.clone()
                        } else {
                            format!("{name}.{p}")
                        });
                    }
                }
            } else if let Ok(cases) = checker.cases(&ty, span) {
                for (_, t) in cases {
                    if let Some(t) = t
                        && !parts(checker, &t, span, seen, depth + 1)?.is_empty()
                    {
                        result.insert(String::new());
                    }
                }
            }
        }
    }
    Ok(Paths::ordinary(result))
}
fn has_affine(c: &Context<'_, '_, '_>, ty: &Ty, span: Span) -> Result<bool, Diagnostic> {
    Ok(!parts(c, ty, span, &mut BTreeSet::new(), 0)?.is_empty())
}
fn introduce(c: &Context<'_, '_, '_>, s: &mut State, b: &Binding) -> Result<(), Diagnostic> {
    let p = parts(c, &b.ty, b.span, &mut BTreeSet::new(), 0)?;
    if !p.is_empty() {
        c.step(
            8 + 3 * crate::package::interface::admission::btree_comparisons(
                s.known
                    .len()
                    .saturating_add(s.live.len())
                    .saturating_add(s.owners.len()),
            ),
            b.span,
        )?;
        s.copy_work(c, b.span)?;
        s.live.insert(b.id, p.into_set());
        s.known.insert(b.id);
        let _resolution = if c.specialization.is_some() {
            let receipt = c.admit_resolution(&b.ty, b.span)?;
            c.step(
                b.name.len()
                    + 8
                    + c.solver
                        .resolution_cost(&b.ty, MAX_INFERENCE_WORK)
                        .unwrap_or(MAX_INFERENCE_WORK),
                b.span,
            )?;
            Some(receipt)
        } else {
            None
        };
        let mut binding = b.clone();
        binding.ty = c.solver.resolve_checked(&b.ty, b.span)?;
        s.owners.insert(b.id, std::sync::Arc::new(binding));
        s.transfers.retain(|(id, _), _| *id != b.id);
    }
    Ok(())
}
fn consume(
    c: &Context<'_, '_, '_>,
    s: &mut State,
    b: &Binding,
    path: &str,
    borrow: bool,
    span: Span,
) -> Result<(), Diagnostic> {
    let all = parts(c, &b.ty, span, &mut BTreeSet::new(), 0)?;
    if all.is_empty() {
        return Ok(());
    }
    if c.specialization.is_some() {
        s.copy_work(c, span)?;
        let searches = crate::package::interface::admission::btree_comparisons(
            s.known
                .len()
                .saturating_add(s.live.len())
                .saturating_add(s.transfers.len())
                .saturating_add(all.len()),
        );
        for item in all.iter() {
            c.step(8, span)?;
            c.step(
                16 + 4 * (item.len() + path.len()) + searches.saturating_mul(12 + 8 * item.len()),
                span,
            )?;
            s.copy_work(c, span)?;
        }
    }
    let wanted = all
        .iter()
        .filter(|p| {
            path.is_empty()
                || *p == path
                || p.starts_with(path) && p.as_bytes().get(path.len()) == Some(&b'.')
                || p.is_empty()
        })
        .cloned()
        .collect::<Vec<_>>();
    if wanted.is_empty() {
        return Ok(());
    }
    if let Some(missing) = wanted
        .iter()
        .find(|p| s.live.get(&b.id).is_none_or(|live| !live.contains(*p)))
    {
        let origins = s
            .transfers
            .get(&(b.id, missing.clone()))
            .map_or(&[][..], Vec::as_slice);
        return Err(c.binding_diagnostic(
            explain::unavailable(
                c.presentation_context(),
                s.owners.get(&b.id).map_or(b, std::sync::Arc::as_ref),
                missing,
                origins,
                &resource_noun(c, &b.ty, span),
                span,
            ),
            s.owners.get(&b.id).map_or(b, std::sync::Arc::as_ref),
        ));
    }
    if !borrow {
        let (at, operation, action) = s.operation.clone().unwrap_or((
            span,
            "transfer ownership".into(),
            OwnershipAction::Transfer,
        ));
        let live = s.live.get_mut(&b.id).expect("available owner");
        for p in wanted {
            live.remove(&p);
            s.transfers.insert(
                (b.id, p),
                vec![Transfer {
                    span: at,
                    operation: operation.clone(),
                    action,
                    conditions: s.conditions.clone(),
                }],
            );
        }
        if live.is_empty() {
            s.live.remove(&b.id);
        }
    }
    Ok(())
}
fn projection(e: &Expr) -> Option<(&Binding, String)> {
    match &e.kind {
        Kind::Binding(b) => Some((b, String::new())),
        Kind::Project(v, field, _) => {
            let (b, p) = projection(v)?;
            Some((
                b,
                if p.is_empty() {
                    field.clone()
                } else {
                    format!("{p}.{field}")
                },
            ))
        }
        _ => None,
    }
}
fn compact(c: &Context<'_, '_, '_>, flow: Flow, span: Span) -> Result<Flow, Diagnostic> {
    let mut unique = BTreeMap::new();
    for (exit, state) in flow {
        state.copy_work(c, span)?;
        let comparisons = crate::package::interface::admission::btree_comparisons(unique.len());
        state.compare_work(c, comparisons, span)?;
        let key = (exit, state.live.clone(), state.known.clone());
        match unique.entry(key) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(state);
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                entry.get_mut().merge_evidence(c, state, span)?;
            }
        }
    }
    if unique.len() > 4096 {
        return Err(type_diagnostics::limit(
            "ownership paths",
            4096,
            unique.len(),
            "R052",
            span,
        ));
    }
    Ok(unique
        .into_iter()
        .map(|((exit, _, _), state)| (exit, state))
        .collect())
}
fn copy_flow(c: &Context<'_, '_, '_>, flow: &Flow, at: Span) -> Result<Flow, Diagnostic> {
    c.step(flow.len().saturating_mul(3), at)?;
    flow.iter()
        .map(|(exit, state)| Ok((*exit, state.copy(c, at)?)))
        .collect()
}
fn continue_expr(
    c: &Context<'_, '_, '_>,
    flow: Flow,
    e: &Expr,
    borrow: bool,
) -> Result<Flow, Diagnostic> {
    let mut out = vec![];
    for (x, s) in flow {
        if x == Exit::Local {
            out.extend(expr(c, e, s, borrow)?);
        } else {
            out.push((x, s));
        }
    }
    compact(c, out, e.span)
}
fn values<'a>(
    c: &Context<'_, '_, '_>,
    es: impl IntoIterator<Item = &'a Expr>,
    s: State,
) -> Result<Flow, Diagnostic> {
    let mut flow = vec![(Exit::Local, s)];
    for e in es {
        flow = continue_expr(c, flow, e, false)?;
    }
    Ok(flow)
}
fn body_span(statement: &Statement) -> Span {
    match statement {
        Statement::Let(binding, _) => binding.span,
        Statement::Return(value) | Statement::Yield(value, _) | Statement::Perform(value) => {
            value.span
        }
        Statement::Exit { span, .. } | Statement::ForEach { span, .. } => *span,
    }
}
fn bindings(p: &Pattern) -> Vec<&Binding> {
    p.bindings()
}
fn check_scope(
    c: &Context<'_, '_, '_>,
    flow: &Flow,
    ids: &BTreeSet<usize>,
    span: Span,
) -> Result<(), Diagnostic> {
    for (_, state) in flow {
        state.compare_work(
            c,
            1 + crate::package::interface::admission::btree_comparisons(ids.len()),
            span,
        )?;
        state.copy_work(c, span)?;
        if let Some((id, paths)) = state.live.iter().find(|(id, _)| ids.contains(id)) {
            let binding = state.owners.get(id).expect("introduced owner");
            let (at, exit) = state.exit.unwrap_or((span, "scope exit"));
            return Err(c.binding_diagnostic(
                explain::unsettled(
                    c.presentation_context(),
                    binding,
                    paths,
                    exit,
                    &resource_noun(c, &binding.ty, at),
                    at,
                    &state.reachable,
                ),
                binding,
            ));
        }
    }
    Ok(())
}
/// The word for the owned resource in `ty`: `stream` for a Stream, otherwise
/// the registered resource kind's own name, such as `Ports` (Design 112,
/// increment 4).
pub(super) fn resource_noun(c: &Checker<'_>, ty: &Ty, span: Span) -> String {
    fn find(c: &Checker<'_>, ty: &Ty, span: Span, depth: usize) -> Option<String> {
        if depth > 16 {
            return None;
        }
        let ty = c.solver.resolve_checked(ty, span).ok()?;
        let Ty::Named(name, args) = &ty else {
            return None;
        };
        if name == "Stream" {
            return Some("stream".into());
        }
        if c.standard_intrinsics.registered_affine(name) {
            return c
                .standard_intrinsics
                .declarations
                .get(name)
                .and_then(|origin| origin.key.name.last().cloned());
        }
        for arg in args {
            if let Some(found) = find(c, arg, span, depth + 1) {
                return Some(found);
            }
        }
        if let Ok(fields) = c.fields(&ty, span) {
            for (_, field, _) in fields {
                if let Some(found) = find(c, &field, span, depth + 1) {
                    return Some(found);
                }
            }
        } else if let Ok(cases) = c.cases(&ty, span) {
            for (_, payload) in cases {
                if let Some(payload) = payload
                    && let Some(found) = find(c, &payload, span, depth + 1)
                {
                    return Some(found);
                }
            }
        }
        None
    }
    find(c, ty, span, 0).unwrap_or_else(|| "stream".into())
}
pub(super) fn affine(c: &Checker<'_>, ty: &Ty, span: Span) -> Result<bool, Diagnostic> {
    has_affine(&Context::ordinary(c), ty, span)
}
pub(super) fn check_all(c: &mut Checker<'_>) -> Result<(), Diagnostic> {
    for f in c.functions.iter().flatten() {
        let mut borrowed = BTreeSet::new();
        for p in &f.parameters {
            if affine(c, &p.binding.ty, p.binding.span)? {
                borrowed.insert(p.label.clone());
            }
        }
        c.borrowed_parameters.insert(f.name.clone(), borrowed);
    }
    for _ in 0..=c.functions.len() {
        let previous = c.borrowed_parameters.clone();
        for f in c.functions.iter().flatten() {
            let context = Context::ordinary(c);
            let mut initial = State::default();
            for p in &f.parameters {
                introduce(&context, &mut initial, &p.binding)?;
            }
            for b in &f.captures {
                introduce(&context, &mut initial, b)?;
            }
            let flow = statements(&context, &f.body, initial.copy(&context, f.span)?)?;
            let borrowed = f
                .parameters
                .iter()
                .filter(|p| {
                    previous
                        .get(&f.name)
                        .is_some_and(|set| set.contains(&p.label))
                        && flow.iter().all(|(_, s)| {
                            s.live.get(&p.binding.id) == initial.live.get(&p.binding.id)
                        })
                })
                .map(|p| p.label.clone())
                .collect();
            c.borrowed_parameters.insert(f.name.clone(), borrowed);
        }
        if previous == c.borrowed_parameters {
            for f in c.functions.iter().flatten() {
                check(c, f)?;
            }
            return Ok(());
        }
    }
    Err(type_diagnostics::limit(
        "ownership summary rounds",
        c.functions.len() + 1,
        c.functions.len() + 2,
        "R052",
        c.functions
            .iter()
            .flatten()
            .next()
            .expect("borrow functions")
            .span,
    ))
}
pub(super) fn check(c: &Checker<'_>, f: &Function) -> Result<(), Diagnostic> {
    check_context(&Context::ordinary(c), f)
}
fn check_context(c: &Context<'_, '_, '_>, f: &Function) -> Result<(), Diagnostic> {
    let mut s = State::empty(c, f.span)?;
    let mut owned = BTreeSet::new();
    for b in f
        .parameters
        .iter()
        .map(|p| &p.binding)
        .chain(f.captures.iter())
    {
        introduce(c, &mut s, b)?;
        c.step(f.parameters.len().saturating_mul(2) + 3, b.span)?;
        let borrowed = match f.parameters.iter().find(|p| p.binding.id == b.id) {
            Some(parameter) => c.borrowed(&f.name, &parameter.label, b.span)?,
            None => false,
        };
        if !borrowed {
            c.step(
                3 + crate::package::interface::admission::btree_comparisons(owned.len()),
                b.span,
            )?;
            owned.insert(b.id);
        }
    }
    let initial = if c.specialization.is_some() {
        Some(s.copy(c, f.span)?)
    } else {
        None
    };
    let flow = statements(c, &f.body, s)?;
    check_scope(c, &flow, &owned, f.span)?;
    if let Some(initial) = initial {
        for parameter in &f.parameters {
            for (_, state) in &flow {
                state.compare_work(
                    c,
                    2 + crate::package::interface::admission::btree_comparisons(state.live.len()),
                    parameter.binding.span,
                )?;
                initial.compare_work(
                    c,
                    2 + crate::package::interface::admission::btree_comparisons(initial.live.len()),
                    parameter.binding.span,
                )?;
            }
            if c.borrowed(&f.name, &parameter.label, parameter.binding.span)?
                && flow.iter().any(|(_, state)| {
                    state.live.get(&parameter.binding.id) != initial.live.get(&parameter.binding.id)
                })
            {
                return Err(instances::borrowed_changed(f, parameter));
            }
        }
    }
    Ok(())
}
/// Recheck each monomorphic instance so generic parameters cannot hide resources.
pub(super) fn check_specialized(
    c: &Checker<'_>,
    f: &Function,
    sub: &BTreeMap<usize, Ty>,
) -> Result<(), Diagnostic> {
    fn b(c: &Checker<'_>, v: &mut Binding, s: &BTreeMap<usize, Ty>) -> Result<(), Diagnostic> {
        v.ty = c.solver.expand(&v.ty, s, v.span)?;
        Ok(())
    }
    fn target(c: &Checker<'_>, t: &mut Target, s: &BTreeMap<usize, Ty>) -> Result<(), Diagnostic> {
        match t {
            Target::Local(v) => e(c, v, s)?,
            Target::Primitive(_, sig) | Target::Standard(_, sig) | Target::Adapter(_, sig) => {
                for (_, t) in &mut sig.parameters {
                    *t = c.solver.expand(
                        t,
                        s,
                        c.module.functions.first().map(|f| f.span).unwrap(),
                    )?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn e(c: &Checker<'_>, v: &mut Expr, s: &BTreeMap<usize, Ty>) -> Result<(), Diagnostic> {
        v.ty = c.solver.expand(&v.ty, s, v.span)?;
        match &mut v.kind {
            Kind::Binding(v) => b(c, v, s)?,
            Kind::Construct { payload, .. } => {
                if let Some(v) = payload {
                    e(c, v, s)?;
                }
            }
            Kind::Record(fs) => {
                for (_, v) in fs {
                    e(c, v, s)?;
                }
            }
            Kind::List(vs) => {
                for v in vs {
                    e(c, v, s)?;
                }
            }
            Kind::Pair(a, z) | Kind::Binary(_, a, z) => {
                e(c, a, s)?;
                e(c, z, s)?;
            }
            Kind::Unary(_, v) | Kind::Project(v, ..) | Kind::Coerce(v) | Kind::Propagate(v, _) => {
                e(c, v, s)?
            }
            Kind::Call {
                target: t,
                arguments,
            } => {
                target(c, t, s)?;
                for (_, v) in arguments {
                    e(c, v, s)?;
                }
            }
            Kind::Function {
                target: t,
                captures,
            } => {
                target(c, t, s)?;
                for v in captures {
                    b(c, v, s)?;
                }
            }
            Kind::Conditional(a, z, d) => {
                e(c, a, s)?;
                e(c, z, s)?;
                e(c, d, s)?;
            }
            Kind::Match { subject, arms, .. } => {
                e(c, subject, s)?;
                for arm in arms {
                    for v in arm.pattern.bindings_mut() {
                        b(c, v, s)?;
                    }
                    if let Some(g) = &mut arm.guard {
                        e(c, g, s)?;
                    }
                    stmts(c, &mut arm.body, s)?;
                }
            }
            Kind::Pipeline {
                initial,
                stages,
                subject,
                result,
            } => {
                e(c, initial, s)?;
                for (v, x) in stages {
                    b(c, v, s)?;
                    e(c, x, s)?;
                }
                b(c, subject, s)?;
                e(c, result, s)?;
            }
            Kind::Repeat {
                state,
                initial,
                body,
                ..
            } => {
                b(c, state, s)?;
                e(c, initial, s)?;
                stmts(c, body, s)?;
            }
            Kind::Extract(v, i) => {
                e(c, v, s)?;
                if let Some(i) = i {
                    e(c, i, s)?;
                }
            }
            Kind::Missing(_) | Kind::Literal(_) => {}
        }
        Ok(())
    }
    fn stmts(
        c: &Checker<'_>,
        vs: &mut [Statement],
        s: &BTreeMap<usize, Ty>,
    ) -> Result<(), Diagnostic> {
        for v in vs {
            match v {
                Statement::Let(v, x) => {
                    b(c, v, s)?;
                    e(c, x, s)?;
                }
                Statement::Return(x) | Statement::Yield(x, _) | Statement::Perform(x) => {
                    e(c, x, s)?
                }
                Statement::Exit { value, .. } => {
                    if let Some(x) = value {
                        e(c, x, s)?;
                    }
                }
                Statement::ForEach {
                    item,
                    index,
                    input,
                    body,
                    ..
                } => {
                    b(c, item, s)?;
                    if let Some((i, _)) = index {
                        b(c, i, s)?;
                    }
                    e(c, input, s)?;
                    stmts(c, body, s)?;
                }
            }
        }
        Ok(())
    }
    let mut f = f.clone();
    for p in &mut f.parameters {
        b(c, &mut p.binding, sub)?;
    }
    for v in &mut f.captures {
        b(c, v, sub)?;
    }
    stmts(c, &mut f.body, sub)?;
    check(c, &f)
}
