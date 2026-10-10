//! Invalid declarations retain their original failure throughout dependent uses.
use super::*;
impl Checker<'_> {
    pub(super) fn propagate_invalid_types(&mut self) {
        if self.invalid_types.is_empty() {
            return;
        }
        let mut dependents: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut collect =
            |owner: &str, parameters: &[ast::TypeParameter], types: Vec<&ast::Type>| {
                let mut pending = types;
                while let Some(ty) = pending.pop() {
                    let name = match ty {
                        ast::Type::Named(n) => Some(&n.name),
                        ast::Type::Applied(n) => {
                            pending.extend(&n.arguments);
                            Some(&n.name)
                        }
                        ast::Type::Function(f) => {
                            pending.extend(f.parameters.iter().map(|(_, t)| t));
                            pending.push(&f.result);
                            None
                        }
                        _ => None,
                    };
                    if let Some(name) = name
                        && !parameters.iter().any(|p| p.name == *name)
                    {
                        dependents
                            .entry(name.clone())
                            .or_default()
                            .insert(owner.into());
                    }
                }
            };
        for declaration in self.declarations.values() {
            match declaration {
                Declaration::Record(r) => collect(
                    &r.name,
                    &r.generics,
                    r.fields.iter().map(|f| &f.ty).collect(),
                ),
                Declaration::Variant(v) => collect(
                    &v.name,
                    &v.generics,
                    v.cases.iter().filter_map(|c| c.payload.as_ref()).collect(),
                ),
            }
        }
        for alias in self.aliases.values() {
            collect(&alias.name, &[], vec![&alias.target]);
        }
        let mut pending: Vec<_> = self.invalid_types.keys().cloned().collect();
        while let Some(name) = pending.pop() {
            for dependent in dependents.get(&name).into_iter().flatten() {
                if !self.invalid_types.contains_key(dependent) {
                    self.invalid_types
                        .insert(dependent.clone(), self.invalid_types[&name].clone());
                    pending.push(dependent.clone());
                }
            }
        }
    }
    pub(super) fn valid_type_dependency(&self, ty: &Ty) -> Result<(), Diagnostic> {
        let mut pending = vec![ty];
        while let Some(ty) = pending.pop() {
            match ty {
                Ty::Named(name, arguments) => {
                    if let Some(error) = self.invalid_types.get(name) {
                        return Err(error.clone());
                    }
                    pending.extend(arguments);
                }
                Ty::Function(parameters, result, _) => {
                    pending.push(result);
                    pending.extend(parameters.iter().map(|(_, t)| t));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

// Dependency extraction is iterative and visits each retained expression once.
fn dependencies(function: &Function) -> (BTreeSet<usize>, bool) {
    enum Node<'a> {
        Expr(&'a Expr),
        Statements(&'a [Statement]),
        Target(&'a Target),
    }
    let mut pending = vec![Node::Statements(&function.body)];
    let mut calls = BTreeSet::new();
    let mut incomplete = false;
    while let Some(node) = pending.pop() {
        match node {
            Node::Target(target) => match target {
                Target::Named(id, _) => {
                    calls.insert(*id);
                }
                Target::Local(e) => pending.push(Node::Expr(e)),
                Target::Primitive(..) | Target::Standard(..) | Target::Adapter(..) => {}
            },
            Node::Statements(statements) => {
                for s in statements {
                    match s {
                        Statement::Let(_, e)
                        | Statement::Return(e)
                        | Statement::Yield(e, _)
                        | Statement::Perform(e) => pending.push(Node::Expr(e)),
                        Statement::Exit { value, .. } => {
                            pending.extend(value.iter().map(Node::Expr))
                        }
                        Statement::ForEach { input, body, .. } => {
                            pending.push(Node::Expr(input));
                            pending.push(Node::Statements(body));
                        }
                    }
                }
            }
            Node::Expr(e) => match &e.kind {
                Kind::Missing(_) => incomplete = true,
                Kind::Literal(_) | Kind::Binding(_) => {}
                Kind::Construct { payload, .. } => {
                    pending.extend(payload.iter().map(|e| Node::Expr(e)))
                }
                Kind::Record(fields) => pending.extend(fields.iter().map(|(_, e)| Node::Expr(e))),
                Kind::Project(e, ..)
                | Kind::Unary(_, e)
                | Kind::Coerce(e)
                | Kind::Propagate(e, _) => pending.push(Node::Expr(e)),
                Kind::List(values) => pending.extend(values.iter().map(Node::Expr)),
                Kind::Pair(a, b) | Kind::Binary(_, a, b) => {
                    pending.push(Node::Expr(a));
                    pending.push(Node::Expr(b));
                }
                Kind::Call { target, arguments } => {
                    pending.push(Node::Target(target));
                    pending.extend(arguments.iter().map(|(_, e)| Node::Expr(e)));
                }
                Kind::Function { target, .. } => pending.push(Node::Target(target)),
                Kind::Conditional(c, a, b) => {
                    pending.push(Node::Expr(c));
                    pending.push(Node::Expr(a));
                    pending.push(Node::Expr(b));
                }
                Kind::Match { subject, arms, .. } => {
                    pending.push(Node::Expr(subject));
                    for arm in arms {
                        pending.extend(arm.guard.iter().map(Node::Expr));
                        pending.push(Node::Statements(&arm.body));
                    }
                }
                Kind::Pipeline {
                    initial,
                    stages,
                    result,
                    ..
                } => {
                    pending.push(Node::Expr(initial));
                    pending.push(Node::Expr(result));
                    pending.extend(stages.iter().map(|(_, e)| Node::Expr(e)));
                }
                Kind::Repeat { initial, body, .. } => {
                    pending.push(Node::Expr(initial));
                    pending.push(Node::Statements(body));
                }
                Kind::Extract(e, index) => {
                    pending.push(Node::Expr(e));
                    pending.extend(index.iter().map(|e| Node::Expr(e)));
                }
            },
        }
    }
    (calls, incomplete)
}
impl Checker<'_> {
    pub(super) fn check_partial_bodies(&mut self) -> Result<(), Diagnostic> {
        let graph: Vec<_> = self
            .functions
            .iter()
            .map(|f| f.as_ref().map_or((BTreeSet::new(), true), dependencies))
            .collect();
        let mut blocked: BTreeSet<_> = graph
            .iter()
            .enumerate()
            .filter_map(|(id, (_, bad))| bad.then_some(id))
            .collect();
        let block_dependents = |blocked: &mut BTreeSet<usize>| {
            let mut reverse: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for (id, (calls, _)) in graph.iter().enumerate() {
                for callee in calls {
                    reverse.entry(*callee).or_default().push(id);
                }
            }
            let mut pending: Vec<_> = blocked.iter().copied().collect();
            while let Some(id) = pending.pop() {
                for caller in reverse.get(&id).into_iter().flatten() {
                    if blocked.insert(*caller) {
                        pending.push(*caller);
                    }
                }
            }
        };
        block_dependents(&mut blocked);
        for requirement in self.requirements.clone() {
            if self.functions.iter().enumerate().any(|(id, f)| {
                blocked.contains(&id)
                    && f.as_ref()
                        .is_some_and(|f| contains(f.span, requirement.span))
            }) {
                continue;
            }
            if let Err(error) = self.check_requirement(&requirement) {
                for (id, f) in self.functions.iter().enumerate() {
                    if f.as_ref()
                        .is_some_and(|f| contains(f.span, requirement.span))
                    {
                        blocked.insert(id);
                    }
                }
                self.report(error)?;
            }
        }
        block_dependents(&mut blocked);
        for (id, function) in self.functions.clone().into_iter().enumerate() {
            if blocked.contains(&id) {
                continue;
            }
            if let Some(function) = function
                && let Err(error) = self
                    .check_determined_stmts(&function.body)
                    .and_then(|_| obligations::check(self, &function))
            {
                self.report(error)?;
                blocked.insert(id);
            }
        }
        block_dependents(&mut blocked);
        let original = self.functions.clone();
        for id in &blocked {
            self.functions[*id] = None;
        }
        // Each failure removes its affected body and dependents; the global
        // diagnostic cap bounds retries of cross-function ownership summaries.
        for _ in 0..ast::MAX_DIAGNOSTICS {
            let error = ownership::check_all(self)
                .and_then(|_| task_ownership::check_all(self))
                .err();
            let Some(error) = error else {
                break;
            };
            let affected = error.labels.iter().filter(|l| l.primary).find_map(|l| {
                self.functions
                    .iter()
                    .enumerate()
                    .filter_map(|(id, f)| {
                        f.as_ref()
                            .filter(|f| contains(f.span, l.span))
                            .map(|f| (id, f.span.range().len()))
                    })
                    .min_by_key(|(_, len)| *len)
                    .map(|(id, _)| id)
            });
            self.report(error)?;
            let Some(id) = affected else {
                break;
            };
            blocked.insert(id);
            block_dependents(&mut blocked);
            for id in &blocked {
                self.functions[*id] = None;
            }
        }
        self.functions = original;
        Ok(())
    }
}
fn contains(outer: Span, inner: Span) -> bool {
    outer.file() == inner.file()
        && outer.revision() == inner.revision()
        && outer.range().start <= inner.range().start
        && inner.range().end <= outer.range().end
}

pub(super) fn resolved(ty: &Ty) -> bool {
    let mut pending = vec![ty];
    while let Some(ty) = pending.pop() {
        match ty {
            Ty::Var(_) => return false,
            Ty::Named(_, args) => pending.extend(args),
            Ty::Function(args, result, _) => {
                pending.push(result);
                pending.extend(args.iter().map(|(_, t)| t));
            }
            _ => {}
        }
    }
    true
}
