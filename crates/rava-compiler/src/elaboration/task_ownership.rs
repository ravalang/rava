//! Follow concrete closure origins at structured task boundaries. Runtime preflight
//! validates dynamically selected graphs with the same Cell/Stream restriction.
use super::checked_rows::CheckedRowView;
use super::*;
mod functions;
mod storage;
mod transfer;
mod worklist;
use functions::{FunctionKey, TaskFunction};
use rava_source::{
    Label,
    diagnostic::{FactValue, Reason},
};
const MAX_WORK: usize = 8_000_000;

type FormalKey = (FunctionKey, usize, usize);
#[derive(Clone, Copy, PartialEq, Eq)]
struct FormalGeneric<'a, 'm> {
    function: TaskFunction<'a, 'm>,
    ordinal: usize,
    rigid: usize,
}
impl FormalGeneric<'_, '_> {
    fn key(self) -> FormalKey {
        (self.function.key(), self.ordinal, self.rigid)
    }
}
#[derive(Clone, Default)]
struct FormalSet<'a, 'm> {
    // Address order serves membership only; observations follow encounter.
    membership: BTreeSet<FormalKey>,
    encounter: Vec<FormalGeneric<'a, 'm>>,
}
impl<'a, 'm> FormalSet<'a, 'm> {
    fn empty(&self) -> bool {
        self.encounter.is_empty() && self.membership.is_empty()
    }
    // The ordinary analyzer creates no symbolic atoms. Admitted transfers use
    // storage's charged union, while this consuming helper preserves its joins.
    #[cfg(test)]
    fn join(&mut self, other: Self) {
        for atom in other.encounter {
            if self.membership.insert(atom.key()) {
                self.encounter.push(atom);
            }
        }
    }
}
impl PartialEq for FormalSet<'_, '_> {
    fn eq(&self, other: &Self) -> bool {
        self.encounter.len() == other.encounter.len()
            && self
                .encounter
                .iter()
                .all(|atom| other.membership.contains(&atom.key()))
    }
}
impl Eq for FormalSet<'_, '_> {}
#[derive(Clone, Default, PartialEq, Eq)]
struct Value<'a, 'm> {
    local: bool,
    formals: FormalSet<'a, 'm>,
    cells: BTreeSet<CellSite>,
    fields: BTreeMap<String, Value<'a, 'm>>,
    items: Vec<Value<'a, 'm>>,
    closures: Vec<Closure<'a, 'm>>,
}
#[derive(Clone, PartialEq, Eq)]
struct Closure<'a, 'm> {
    function: TaskFunction<'a, 'm>,
    captures: Environment<'a, 'm>,
    generic_facts: GenericFacts<'a, 'm>,
}
impl<'a, 'm> Value<'a, 'm> {
    fn empty(&self) -> bool {
        !self.local
            && self.formals.empty()
            && self.cells.is_empty()
            && self.fields.is_empty()
            && self.items.is_empty()
            && self.closures.is_empty()
    }
    // Scalar-only structure contributes no ownership facts. Removing it keeps
    // loops that construct ordinary immutable trees at a constant summary size.
    #[cfg(test)]
    fn prune(&mut self) {
        self.fields.retain(|_, value| {
            value.prune();
            !value.empty()
        });
        self.items.retain_mut(|value| {
            value.prune();
            !value.empty()
        });
        for closure in &mut self.closures {
            closure.captures.retain(|_, value| {
                value.prune();
                !value.empty()
            });
            // Generic ordinals remain present even when an actual is scalar.
            for fact in &mut closure.generic_facts {
                fact.prune();
            }
        }
    }
    #[cfg(test)]
    fn contains_local(&self) -> bool {
        self.local
            || self.fields.values().any(Self::contains_local)
            || self.items.iter().any(Self::contains_local)
            || self
                .closures
                .iter()
                .any(|f| f.captures.values().any(Self::contains_local))
    }
    #[cfg(test)]
    fn join(&mut self, other: Self) {
        self.local |= other.local;
        self.formals.join(other.formals);
        self.cells.extend(other.cells);
        for (field, value) in other.fields {
            self.fields.entry(field).or_default().join(value);
        }
        for item in other.items {
            if !self.items.contains(&item) {
                self.items.push(item);
            }
        }
        for closure in other.closures {
            if !self.closures.contains(&closure) {
                self.closures.push(closure);
            }
        }
    }
    #[cfg(test)]
    fn field(&self, field: &str) -> Self {
        let mut result = self.fields.get(field).cloned().unwrap_or_else(|| Self {
            local: self.local,
            ..Self::default()
        });
        result.formals.join(self.formals.clone());
        result
    }
    #[cfg(test)]
    fn element(&self) -> Self {
        let mut result = Self {
            local: self.local,
            formals: self.formals.clone(),
            ..Self::default()
        };
        for item in &self.items {
            result.join(item.clone());
        }
        result
    }
    #[cfg(test)]
    fn functions(&self, out: &mut Vec<Closure<'a, 'm>>) {
        out.extend(self.closures.iter().cloned());
        for value in self.fields.values().chain(self.items.iter()) {
            value.functions(out);
        }
    }
}
#[derive(Default)]
#[cfg(test)]
struct Exits<'a, 'm> {
    returned: Value<'a, 'm>,
    yielded: Value<'a, 'm>,
    finished: Value<'a, 'm>,
    next: Value<'a, 'm>,
}
type Environment<'a, 'm> = BTreeMap<usize, Value<'a, 'm>>;

/// Each name a pattern binds holds the part of `value` at its position.
#[cfg(test)]
fn bind_pattern<'a, 'm>(
    pattern: &Pattern,
    value: &Value<'a, 'm>,
    environment: &mut Environment<'a, 'm>,
) {
    match pattern {
        Pattern::Bind(binding) => {
            environment.insert(binding.id, value.clone());
        }
        Pattern::Case {
            payload: Some(payload),
            ..
        } => bind_pattern(payload, &value.element(), environment),
        Pattern::Fields(fields, _) => {
            for (name, binding) in fields {
                environment.insert(binding.id, value.field(name));
            }
        }
        Pattern::Cons { head, tail, .. } => {
            environment.insert(head.id, value.element());
            environment.insert(tail.id, value.clone());
        }
        Pattern::Pair { left, right, .. } => {
            bind_pattern(left, &value.field("left"), environment);
            bind_pattern(right, &value.field("right"), environment);
        }
        Pattern::Any(_) | Pattern::Literal(_) | Pattern::Case { payload: None, .. } => {}
    }
}
type GenericFacts<'a, 'm> = Vec<Value<'a, 'm>>;
type Site = (rava_source::FileId, rava_source::RevisionId, usize, usize);
fn site(span: Span) -> Site {
    (
        span.file(),
        span.revision(),
        span.range().start,
        span.range().end,
    )
}
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct CellSite {
    allocation: Site,
    calls: Vec<Site>,
    owner: usize,
    context: Option<worklist::TransferKey>,
}
#[derive(Clone, Default, PartialEq, Eq)]
struct CellState<'a, 'm> {
    contents: Value<'a, 'm>,
    multiple: bool,
}
type CellStore<'a, 'm> = BTreeMap<CellSite, CellState<'a, 'm>>;
#[cfg(test)]
fn join_stores<'a, 'm>(into: &mut CellStore<'a, 'm>, from: CellStore<'a, 'm>) {
    for (site, state) in from {
        let target = into.entry(site).or_default();
        target.contents.join(state.contents);
        target.multiple |= state.multiple;
    }
}
#[cfg(test)]
struct Analysis<'a, 'm> {
    view: CheckedRowView<'a, 'm>,
    work: usize,
    active: BTreeSet<FunctionKey>,
    cells: CellStore<'a, 'm>,
    calls: Vec<Site>,
    origins: BTreeMap<Site, Span>,
}
#[cfg(test)]
impl<'a, 'm> Analysis<'a, 'm> {
    fn surface_type(
        view: CheckedRowView<'_, '_>,
        ty: &Ty,
        span: Span,
    ) -> Result<String, Diagnostic> {
        view.checker()
            .solver
            .resolve_checked(ty, span)
            .ok()
            .filter(Ty::is_determined)
            .map_or_else(
                || Ok("unknown".into()),
                |t| view.checker().display_type(&t, span),
            )
    }

    fn boundary(
        &self,
        reason: Reason,
        source: &Expr,
        operation: &str,
        value: &Value<'a, 'm>,
        callback: Option<TaskFunction<'a, 'm>>,
    ) -> Diagnostic {
        let result = reason == Reason::TaskResult;
        let result_type = if let Ok(Ty::Named(_, items)) = self
            .view
            .checker()
            .solver
            .resolve_checked(&source.ty, source.span)
            && let Some(Ty::Function(_, result, _)) = items.first()
        {
            Some(result.as_ref().clone())
        } else {
            None
        };
        let observed = if result {
            result_type.as_ref().unwrap_or(&source.ty)
        } else {
            &source.ty
        };
        let mut diagnostic = ownership_diagnostics::operation(
            self.view.checker(),
            reason,
            observed,
            operation,
            if result {
                "This task result contains a Cell or stream owned by the worker."
            } else {
                "These tasks capture a Cell or stream owned by the submitting task."
            },
            if result {
                "Return ordinary immutable data; keep each Cell and stream inside the task that owns it."
            } else {
                "Pass immutable input to each task, then create and settle its Cell or stream inside that task."
            },
            source.span,
        );
        let evidence = diagnostic.explanation.as_mut().expect("task evidence");
        if result && let Some(callback) = callback {
            let function = callback.body();
            let resolved = callback
                .view
                .checker()
                .solver
                .resolve_checked(&function.signature.result, function.span)
                .ok();
            let name = presentation::rendered!(Self::surface_type(
                callback.view,
                &function.signature.result,
                function.span
            ));
            if let Some(fact) = evidence
                .facts
                .iter_mut()
                .find(|fact| matches!(fact.value, FactValue::ActualType(_)))
            {
                fact.value = FactValue::ActualType(name);
                fact.knowledge = if resolved.as_ref().is_some_and(Ty::is_determined) {
                    rava_source::diagnostic::Knowledge::Established
                } else {
                    rava_source::diagnostic::Knowledge::Incomplete
                };
            }
        }

        let mut callbacks = Vec::new();
        let mut pending = vec![value];
        let mut cell_origins = BTreeSet::new();
        for visited in 0..256 {
            let Some(value) = pending.pop() else {
                break;
            };
            callbacks.extend(
                value
                    .closures
                    .iter()
                    .take(3usize.saturating_sub(callbacks.len())),
            );
            for cell in value.cells.iter().take(4) {
                if cell_origins.len() < 4 {
                    cell_origins.insert(cell.allocation);
                }
            }
            let remaining = 255usize.saturating_sub(visited + pending.len());
            pending.extend(
                value
                    .fields
                    .values()
                    .chain(value.items.iter())
                    .chain(value.closures.iter().flat_map(|c| c.captures.values()))
                    .take(remaining),
            );
        }
        let mut callback_ids = Vec::new();
        for id in callbacks.iter().map(|c| c.function).chain(callback) {
            if !callback_ids.contains(&id) {
                callback_ids.push(id);
            }
        }
        for id in callback_ids.into_iter().take(3) {
            let f = id.body();
            let view = id.view;
            evidence.fact(
                FactValue::Signature {
                    name: if f.lambda {
                        "task callback".into()
                    } else {
                        presentation::rendered!(
                            presentation::rendered!(view.checker().presentation(
                                f.span,
                                &[],
                                &[&f.name]
                            ))
                            .name(&f.name)
                        )
                    },
                    parameters: presentation::rendered!(
                        f.signature
                            .parameters
                            .iter()
                            .map(|(label, ty)| Self::surface_type(view, ty, f.span)
                                .map(|ty| (label.clone(), ty)))
                            .collect::<Result<Vec<_>, Diagnostic>>()
                    ),
                    result: presentation::rendered!(Self::surface_type(
                        view,
                        &f.signature.result,
                        f.span
                    )),
                    effects: effect_strings(f.signature.effects),
                },
                Some(f.span),
            );
            diagnostic.labels.push(Label {
                span: f.span,
                message: "this callback runs in the worker task".into(),
                primary: false,
            });
            for b in f.captures.iter().take(8) {
                if callbacks.iter().any(|c| {
                    c.function == id && c.captures.get(&b.id).is_some_and(Value::contains_local)
                }) {
                    evidence.fact(
                        FactValue::Binding {
                            name: b.name.clone(),
                            value_type: presentation::rendered!(Self::surface_type(
                                view, &b.ty, b.span
                            )),
                            label: b.parameter.as_ref().map(|p| p.1.clone()),
                        },
                        Some(b.span),
                    );
                    diagnostic.labels.push(Label {
                        span: b.span,
                        message: format!(
                            "`{}` is captured here as {}",
                            b.name,
                            presentation::rendered!(Self::surface_type(view, &b.ty, b.span))
                        ),
                        primary: false,
                    });
                }
            }
        }
        for origin in cell_origins {
            if let Some(span) = self.origins.get(&origin) {
                evidence.fact(
                    FactValue::Operation("create task-local Cell".into()),
                    Some(*span),
                );
                diagnostic.labels.push(Label {
                    span: *span,
                    message: "this Cell belongs to the task that creates it".into(),
                    primary: false,
                });
            }
        }
        diagnostic
    }

    fn tick(&mut self, span: Span) -> Result<(), Diagnostic> {
        self.work += 1;
        if self.work > MAX_WORK {
            return Err(type_diagnostics::limit(
                "task capture analysis steps",
                MAX_WORK,
                self.work,
                "R058",
                span,
            ));
        }
        if self.active.len() > 64 {
            return Err(type_diagnostics::limit(
                "task capture call depth",
                64,
                self.active.len(),
                "R058",
                span,
            ));
        }
        Ok(())
    }
    fn summary(&mut self, value: &Value<'a, 'm>, span: Span) -> Result<(), Diagnostic> {
        let mut pending = vec![(value, 0usize)];
        let mut count = 0;
        while let Some((value, depth)) = pending.pop() {
            count += 1;
            if depth > MAX_TYPE_DEPTH {
                return Err(type_diagnostics::limit(
                    "task capture type levels",
                    MAX_TYPE_DEPTH,
                    depth,
                    "R058",
                    span,
                ));
            }
            if count > MAX_MATERIALIZED_TYPE_NODES {
                return Err(type_diagnostics::limit(
                    "task capture nodes",
                    MAX_MATERIALIZED_TYPE_NODES,
                    count,
                    "R058",
                    span,
                ));
            }
            pending.extend(
                value
                    .fields
                    .values()
                    .chain(value.items.iter())
                    .map(|v| (v, depth + 1)),
            );
            for closure in &value.closures {
                pending.extend(closure.captures.values().map(|v| (v, depth + 1)));
            }
        }
        self.work = self.work.saturating_add(count);
        self.tick(span)
    }
    fn check_store(&mut self, span: Span) -> Result<(), Diagnostic> {
        if self.cells.len() > MAX_MATERIALIZED_TYPE_NODES {
            return Err(type_diagnostics::limit(
                "task capture cell sites",
                MAX_MATERIALIZED_TYPE_NODES,
                self.cells.len(),
                "R058",
                span,
            ));
        }
        // Store values contain identities, keeping Cell cycles out of the summary tree.
        for state in self.cells.values().cloned().collect::<Vec<_>>() {
            self.summary(&state.contents, span)?;
        }
        Ok(())
    }
    fn typed(&self, ty: &Ty, span: Span, seen: &mut BTreeSet<Ty>) -> Value<'a, 'm> {
        let Ok(ty) = self.view.checker().solver.resolve_checked(ty, span) else {
            return Value::default();
        };
        if !seen.insert(ty.clone()) {
            return Value::default();
        }
        let Ty::Named(name, args) = &ty else {
            return Value::default();
        };
        if matches!(name.as_str(), "Cell" | "Stream")
            || self
                .view
                .checker()
                .standard_intrinsics
                .registered_affine(name)
        {
            return Value {
                local: true,
                ..Value::default()
            };
        }
        if name == "List" || name == "Option" || name == "Outcome" {
            return Value {
                items: args
                    .iter()
                    .map(|t| self.typed(t, span, &mut seen.clone()))
                    .collect(),
                ..Value::default()
            };
        }
        if let Ok(fields) = self.view.checker().fields(&ty, span) {
            return Value {
                fields: fields
                    .into_iter()
                    .map(|(n, t, _)| (n, self.typed(&t, span, &mut seen.clone())))
                    .collect(),
                ..Value::default()
            };
        }
        if let Ok(cases) = self.view.checker().cases(&ty, span) {
            return Value {
                items: cases
                    .into_iter()
                    .filter_map(|(_, t)| t.map(|t| self.typed(&t, span, &mut seen.clone())))
                    .collect(),
                ..Value::default()
            };
        }
        Value::default()
    }
    fn initial(&self, b: &Binding) -> Value<'a, 'm> {
        self.typed(&b.ty, b.span, &mut BTreeSet::new())
    }
    fn binding(&self, env: &Environment<'a, 'm>, b: &Binding) -> Value<'a, 'm> {
        env.get(&b.id).cloned().unwrap_or_else(|| self.initial(b))
    }
    fn function(
        &mut self,
        function: TaskFunction<'a, 'm>,
        captures: &Environment<'a, 'm>,
        args: &[(String, Value<'a, 'm>)],
        call_span: Span,
    ) -> Result<Value<'a, 'm>, Diagnostic> {
        let f = function.body();
        self.tick(f.span)?;
        let caller = std::mem::replace(&mut self.view, function.view);
        let key = function.key();
        if !self.active.insert(key) {
            let mut result = self.typed(&f.signature.result, f.span, &mut BTreeSet::new());
            if matches!(
                &f.signature.result,
                Ty::Function(..) | Ty::Named(..) | Ty::Rigid { .. } | Ty::Var(..)
            ) {
                result.local |= args.iter().any(|(_, v)| v.contains_local())
                    || captures.values().any(Value::contains_local);
            }
            self.view = caller;
            return Ok(result);
        }
        self.calls.push(site(call_span));
        let mut env = f
            .captures
            .iter()
            .map(|b| (b.id, self.binding(captures, b)))
            .collect::<Environment>();
        for parameter in &f.parameters {
            let value = args
                .iter()
                .find(|(n, _)| n == &parameter.label)
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| self.initial(&parameter.binding));
            env.insert(parameter.binding.id, value);
        }
        for capture in &f.captures {
            env.entry(capture.id)
                .or_insert_with(|| self.initial(capture));
        }
        let mut exits = Exits::default();
        let outcome = self.statements(&f.body, &mut env, &mut exits);
        self.active.remove(&key);
        self.calls.pop();
        self.view = caller;
        outcome?;
        Ok(exits.returned)
    }
    fn statements(
        &mut self,
        body: &[Statement],
        env: &mut Environment<'a, 'm>,
        exits: &mut Exits<'a, 'm>,
    ) -> Result<(), Diagnostic> {
        for statement in body {
            match statement {
                Statement::Let(binding, value) => {
                    let value = self.expr(value, env, exits)?;
                    env.insert(binding.id, value);
                }
                Statement::Return(value) => {
                    let value = self.expr(value, env, exits)?;
                    exits.returned.join(value);
                    break;
                }
                Statement::Yield(value, _) => {
                    let value = self.expr(value, env, exits)?;
                    exits.yielded.join(value);
                    break;
                }
                Statement::Perform(value) => {
                    self.expr(value, env, exits)?;
                }
                Statement::Exit { kind, value, .. } => {
                    if let Some(value) = value {
                        let value = self.expr(value, env, exits)?;
                        match kind {
                            ast::LoopExit::Finish => exits.finished.join(value),
                            ast::LoopExit::Next => exits.next.join(value),
                            _ => (),
                        }
                    }
                    break;
                }
                Statement::ForEach {
                    item,
                    index,
                    input,
                    body,
                    ..
                } => {
                    let value = self.expr(input, env, exits)?;
                    let mut child = env.clone();
                    child.insert(item.id, value.element());
                    if let Some((index, _)) = index {
                        child.insert(index.id, Value::default());
                    }
                    loop {
                        let before = self.cells.clone();
                        self.statements(body, &mut child.clone(), exits)?;
                        join_stores(&mut self.cells, before.clone());
                        self.check_store(input.span)?;
                        if before == self.cells {
                            break;
                        }
                    }
                }
            }
        }
        Ok(())
    }
    fn expr(
        &mut self,
        e: &Expr,
        env: &Environment<'a, 'm>,
        exits: &mut Exits<'a, 'm>,
    ) -> Result<Value<'a, 'm>, Diagnostic> {
        self.tick(e.span)?;
        let mut result = match &e.kind {
            Kind::Missing(_) | Kind::Literal(_) => Value::default(),
            Kind::Binding(b) => self.binding(env, b),
            Kind::Construct { payload, .. } => Value {
                items: payload
                    .iter()
                    .map(|v| self.expr(v, env, exits))
                    .collect::<Result<_, _>>()?,
                ..Value::default()
            },
            Kind::Record(fields) => Value {
                fields: fields
                    .iter()
                    .map(|(n, e)| Ok((n.clone(), self.expr(e, env, exits)?)))
                    .collect::<Result<_, Diagnostic>>()?,
                ..Value::default()
            },
            Kind::List(values) => Value {
                items: values
                    .iter()
                    .map(|v| self.expr(v, env, exits))
                    .collect::<Result<_, _>>()?,
                ..Value::default()
            },
            Kind::Pair(a, b) => Value {
                fields: BTreeMap::from([
                    ("left".into(), self.expr(a, env, exits)?),
                    ("right".into(), self.expr(b, env, exits)?),
                ]),
                ..Value::default()
            },
            Kind::Project(v, field, _) => self.expr(v, env, exits)?.field(field),
            Kind::Unary(_, v) => {
                self.expr(v, env, exits)?;
                Value::default()
            }
            Kind::Binary(_, a, b) => {
                self.expr(a, env, exits)?;
                self.expr(b, env, exits)?;
                Value::default()
            }
            Kind::Coerce(v) => self.expr(v, env, exits)?,
            Kind::Conditional(c, a, b) => {
                self.expr(c, env, exits)?;
                let incoming = self.cells.clone();
                let mut v = self.expr(a, env, exits)?;
                let left = std::mem::replace(&mut self.cells, incoming);
                v.join(self.expr(b, env, exits)?);
                join_stores(&mut self.cells, left);
                v
            }
            Kind::Function { target, captures } => {
                let captures = captures
                    .iter()
                    .map(|b| (b.id, self.binding(env, b)))
                    .collect();
                match target {
                    Target::Named(function, _) => Value {
                        closures: vec![Closure {
                            function: TaskFunction::new(self.view, *function, e.span)?,
                            captures,
                            generic_facts: Vec::new(),
                        }],
                        ..Value::default()
                    },
                    Target::Local(value) => self.expr(value, env, exits)?,
                    Target::Primitive(_, _) | Target::Standard(_, _) | Target::Adapter(_, _) => {
                        Value::default()
                    }
                }
            }
            Kind::Call { target, arguments } => {
                let args = arguments
                    .iter()
                    .map(|(n, v)| Ok((n.clone(), self.expr(v, env, exits)?)))
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                match target {
                    Target::Named(id, _) => self.function(
                        TaskFunction::new(self.view, *id, e.span)?,
                        env,
                        &args,
                        e.span,
                    )?,
                    Target::Local(value) => {
                        let value = self.expr(value, env, exits)?;
                        let incoming = self.cells.clone();
                        let mut outgoing = CellStore::new();
                        let mut result = Value::default();
                        let known = !value.closures.is_empty();
                        for closure in value.closures {
                            self.cells = incoming.clone();
                            result.join(self.function(
                                closure.function,
                                &closure.captures,
                                &args,
                                e.span,
                            )?);
                            join_stores(&mut outgoing, std::mem::take(&mut self.cells));
                        }
                        self.cells = if known { outgoing } else { incoming };
                        result
                    }
                    Target::Primitive(name, _)
                        if name == "run tasks" || name == "run until imperfect" =>
                    {
                        let (source, jobs) = arguments
                            .iter()
                            .find(|(n, _)| n == "in")
                            .zip(args.iter().find(|(n, _)| n == "in"))
                            .map(|((_, s), (_, v))| (s, v))
                            .ok_or_else(|| {
                                crate::failures::internal(
                                    crate::failures::Check::TaskJobsArgumentMissing,
                                    "R058",
                                    e.span,
                                )
                            })?;
                        if jobs.contains_local() {
                            return Err(self.boundary(
                                Reason::TaskCapture,
                                source,
                                name,
                                jobs,
                                None,
                            ));
                        }
                        let mut closures = vec![];
                        jobs.functions(&mut closures);
                        for closure in closures {
                            let result =
                                self.function(closure.function, &closure.captures, &[], e.span)?;
                            if result.contains_local() {
                                return Err(self.boundary(
                                    Reason::TaskResult,
                                    source,
                                    name,
                                    &result,
                                    Some(closure.function),
                                ));
                            }
                        }
                        if let Ok(Ty::Named(_, items)) = self
                            .view
                            .checker()
                            .solver
                            .resolve_checked(&source.ty, source.span)
                            && let Some(Ty::Function(_, result, _)) = items.first()
                            && self
                                .typed(result, source.span, &mut BTreeSet::new())
                                .contains_local()
                        {
                            let value = self.typed(result, source.span, &mut BTreeSet::new());
                            return Err(self.boundary(
                                Reason::TaskResult,
                                source,
                                name,
                                &value,
                                None,
                            ));
                        }
                        Value::default()
                    }
                    Target::Primitive(name, _) if name == "new cell" => {
                        let contents = args
                            .iter()
                            .find(|(label, _)| label == "value")
                            .map_or_else(Value::default, |(_, value)| value.clone());
                        self.origins.insert(site(e.span), e.span);
                        let allocation = CellSite {
                            owner: std::ptr::from_ref(self.view.checker()) as usize,
                            allocation: site(e.span),
                            calls: self.calls.clone(),
                            context: None,
                        };
                        if let Some(existing) = self.cells.get_mut(&allocation) {
                            existing.contents.join(contents);
                            existing.multiple = true;
                        } else {
                            self.cells.insert(
                                allocation.clone(),
                                CellState {
                                    contents,
                                    multiple: false,
                                },
                            );
                        }
                        Value {
                            local: true,
                            cells: BTreeSet::from([allocation]),
                            ..Value::default()
                        }
                    }
                    Target::Primitive(name, _) if name == "read cell" => {
                        let mut result = self.typed(&e.ty, e.span, &mut BTreeSet::new());
                        if let Some((_, value)) = args.iter().find(|(label, _)| label == "from") {
                            for allocation in &value.cells {
                                if let Some(state) = self.cells.get(allocation) {
                                    result.join(state.contents.clone());
                                }
                            }
                        }
                        result
                    }
                    Target::Primitive(name, _) if name == "write cell" => {
                        if let (Some((_, target)), Some((_, contents))) = (
                            args.iter().find(|(label, _)| label == "to"),
                            args.iter().find(|(label, _)| label == "value"),
                        ) {
                            for allocation in &target.cells {
                                let state = self.cells.entry(allocation.clone()).or_default();
                                if target.cells.len() == 1 && !state.multiple {
                                    state.contents = contents.clone();
                                } else {
                                    state.contents.join(contents.clone());
                                }
                            }
                        }
                        self.check_store(e.span)?;
                        Value::default()
                    }
                    // Workers run on their own tasks: plans capture nothing
                    // task-local, and a worker's result never holds its Ports
                    // (Design 112, increment 4).
                    Target::Standard(intrinsic, _)
                        if intrinsic.operation == rava_core::CollectionOp::RunWorkers =>
                    {
                        let name = "run workers";
                        let (source, plans) = arguments
                            .iter()
                            .find(|(n, _)| n == "in")
                            .zip(args.iter().find(|(n, _)| n == "in"))
                            .map(|((_, s), (_, v))| (s, v))
                            .ok_or_else(|| {
                                crate::failures::internal(
                                    crate::failures::Check::TaskJobsArgumentMissing,
                                    "R058",
                                    e.span,
                                )
                            })?;
                        if plans.contains_local() {
                            return Err(self.boundary(
                                Reason::TaskCapture,
                                source,
                                name,
                                plans,
                                None,
                            ));
                        }
                        let mut closures = vec![];
                        plans.functions(&mut closures);
                        let ports = Value {
                            local: true,
                            ..Value::default()
                        };
                        for closure in closures {
                            let result = self.function(
                                closure.function,
                                &closure.captures,
                                &[("ports".into(), ports.clone())],
                                e.span,
                            )?;
                            if result.contains_local() {
                                return Err(self.boundary(
                                    Reason::TaskResult,
                                    source,
                                    name,
                                    &result,
                                    Some(closure.function),
                                ));
                            }
                        }
                        self.typed(&e.ty, e.span, &mut BTreeSet::new())
                    }
                    // A message crosses to another worker: nothing task-local.
                    Target::Standard(intrinsic, _)
                        if intrinsic.operation == rava_core::CollectionOp::SendItem =>
                    {
                        if let Some(((_, source), (_, value))) = arguments
                            .iter()
                            .find(|(n, _)| n == "value")
                            .zip(args.iter().find(|(n, _)| n == "value"))
                            && value.contains_local()
                        {
                            return Err(self.boundary(
                                Reason::TaskCapture,
                                source,
                                "send item",
                                value,
                                None,
                            ));
                        }
                        self.typed(&e.ty, e.span, &mut BTreeSet::new())
                    }
                    Target::Standard(..) | Target::Adapter(..) => {
                        self.typed(&e.ty, e.span, &mut BTreeSet::new())
                    }
                    Target::Primitive(name, _) => {
                        let mut result = self.typed(&e.ty, e.span, &mut BTreeSet::new());
                        if [
                            "append",
                            "concatenate",
                            "concatenate lists",
                            "collect perfect",
                            "partition outcomes",
                            "map outcomes",
                            "process sequentially",
                            "process until imperfect",
                            "unique values",
                            "ordered values",
                            "ordered entries",
                            "checked dictionary",
                        ]
                        .contains(&name.as_str())
                        {
                            for (_, v) in args {
                                result.join(v);
                            }
                        }
                        result
                    }
                }
            }
            Kind::Match { subject, arms, .. } => {
                let value = self.expr(subject, env, exits)?;
                let incoming = self.cells.clone();
                let mut outgoing = CellStore::new();
                let mut result = Value::default();
                for arm in arms {
                    self.cells = incoming.clone();
                    let mut child = env.clone();
                    bind_pattern(&arm.pattern, &value, &mut child);
                    if let Some(guard) = &arm.guard {
                        self.expr(guard, &child, exits)?;
                    }
                    let mut branch = Exits::default();
                    self.statements(&arm.body, &mut child, &mut branch)?;
                    result.join(branch.yielded);
                    exits.returned.join(branch.returned);
                    exits.finished.join(branch.finished);
                    exits.next.join(branch.next);
                    join_stores(&mut outgoing, std::mem::take(&mut self.cells));
                }
                self.cells = outgoing;
                result
            }
            Kind::Pipeline {
                initial,
                stages,
                subject,
                result,
            } => {
                let mut value = self.expr(initial, env, exits)?;
                let mut child = env.clone();
                for (binding, stage) in stages {
                    child.insert(binding.id, value);
                    value = self.expr(stage, &child, exits)?;
                }
                child.insert(subject.id, value);
                self.expr(result, &child, exits)?
            }
            Kind::Repeat {
                state,
                initial,
                body,
                ..
            } => {
                let mut value = self.expr(initial, env, exits)?;
                let mut result = Value::default();
                loop {
                    let before = value.clone();
                    let before_store = self.cells.clone();
                    let mut child = env.clone();
                    child.insert(state.id, value.clone());
                    let mut branch = Exits::default();
                    self.statements(body, &mut child, &mut branch)?;
                    value.join(branch.next);
                    result.join(branch.finished);
                    exits.returned.join(branch.returned);
                    join_stores(&mut self.cells, before_store.clone());
                    self.summary(&value, e.span)?;
                    self.check_store(e.span)?;
                    if before == value && before_store == self.cells {
                        break;
                    }
                }
                result
            }
            Kind::Propagate(value, _) => self.expr(value, env, exits)?.element(),
            Kind::Extract(value, index) => {
                if let Some(index) = index {
                    self.expr(index, env, exits)?;
                }
                Value {
                    items: vec![self.expr(value, env, exits)?.element()],
                    ..Value::default()
                }
            }
        };
        self.summary(&result, e.span)?;
        result.prune();
        Ok(result)
    }
}
fn has_http_transfer(checker: &Checker<'_>) -> bool {
    checker
        .standard_intrinsics
        .entries
        .iter()
        .any(|(_, intrinsic)| intrinsic.operation == rava_core::CollectionOp::HttpServe)
}

fn transfer_root(function: &Function, http_transfer: bool) -> bool {
    if function.signature.effects & 128 != 0 {
        return true;
    }
    if !http_transfer || function.signature.effects & 4 == 0 {
        return false;
    }
    // Attested standard wrappers are visited with their caller's actual values.
    // Independently seeding every HTTP client wrapper expands large response
    // types even though those wrappers create no isolated handler runtime.
    // Project, dependency and unattributed Network functions remain roots.
    !matches!(
        function.source_origin.as_ref().map(|origin| &origin.declaration.module),
        Some(rava_source::identity::ModuleIdentity::Standard { bundle_digest, .. })
            if bundle_digest == rava_stdlib::BUNDLE_DIGEST
    )
}

pub(super) fn check_all(checker: &Checker<'_>) -> Result<(), Diagnostic> {
    let http_transfer = has_http_transfer(checker);
    let Some(at) = checker
        .functions
        .iter()
        .flatten()
        .find(|function| transfer_root(function, http_transfer))
        .map(|function| function.span)
    else {
        return Ok(());
    };
    check_roots(checker, None, 0, at).map(|_| ())
}

/// Shared imported checking retains exact local roots until final replay ends.
/// The returned receipt is the maximum additional storage above the caller.
pub(super) fn check_imported(
    checker: &Checker<'_>,
    store: &checked_rows::store::CheckedRowStore<'_>,
    retained_metadata: usize,
    at: Span,
) -> Result<usize, Diagnostic> {
    check_roots(checker, Some(store), retained_metadata, at)
}

fn check_roots(
    checker: &Checker<'_>,
    store: Option<&checked_rows::store::CheckedRowStore<'_>>,
    retained_metadata: usize,
    at: Span,
) -> Result<usize, Diagnostic> {
    let http_transfer = has_http_transfer(checker)
        || store.is_some_and(|store| store.views().any(|view| has_http_transfer(view.checker())));
    if checker
        .functions
        .iter()
        .flatten()
        .all(|function| !transfer_root(function, http_transfer))
    {
        return Ok(0);
    }
    use crate::package::interface::admission::{Budget, MAXIMUM};
    use std::mem::size_of;
    let mut budget = Budget::package(MAXIMUM, at, "task root metadata bytes");
    budget.reserve(retained_metadata + size_of::<Vec<TaskFunction<'_, '_>>>())?;
    let count = checker.functions.iter().flatten().count();
    let mut roots = budget.vector(count)?;
    let view = CheckedRowView::new(checker);
    for (ordinal, body) in checker.functions.iter().enumerate() {
        if let Some(body) = body {
            roots.push(TaskFunction::new(view, ordinal, body.span)?);
        }
    }
    let checks = transfer::check(&roots, store, budget.used(), at)?;
    if roots
        .iter()
        .any(|root| root.body().signature.rigids.is_empty())
    {
        checks.require_concrete(at)?;
        if !checks
            .concrete()
            .is_some_and(|checked| checked.validates(&roots, store))
        {
            return Err(interface_concepts::reference_failure(
                "checked task roots",
                "Task settlement must retain the exact checked roots and their optional completed store.",
                at,
            ));
        }
    }
    let peak = budget.peak().max(checks.peak_metadata_bytes());
    drop(checks);
    drop(roots);
    Ok(peak.saturating_sub(retained_metadata))
}

#[cfg(test)]
mod tests;
