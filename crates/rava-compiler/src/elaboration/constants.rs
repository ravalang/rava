//! Pure, monomorphic constants become shared immutable function captures.
use super::*;
use rava_source::{
    Label,
    diagnostic::{Explanation, FactValue, Reason},
};
pub(super) fn cycle(nodes: Vec<String>, origins: &[Span], focus: Span) -> Diagnostic {
    let mut e = Explanation::new(Reason::InitializationCycle);
    e.fact(
        FactValue::Cycle {
            kind: "constant initialization".into(),
            nodes: nodes.clone(),
        },
        Some(focus),
    );
    e.fact(FactValue::Requirement { rule: "R066".into(), detail: "A constant must be initialized before its value is read, including reads through functions or closures.".into() }, Some(focus));
    let mut d = issue(
        "E_INIT_CYCLE",
        "R066",
        "These constants need one another before any of them has a value.",
        focus,
    );
    d.notes.push(format!("The dependency returns to its starting point: {}. Give the cycle an independent starting value, or move the dependent work into a function called after initialization.", nodes.join(" → ")));
    for at in origins.iter().filter(|s| **s != focus).take(8) {
        if !d.labels.iter().any(|l| l.span == *at) {
            d.labels.push(Label {
                span: *at,
                message: "This constant or read is part of the dependency.".into(),
                primary: false,
            });
        }
    }
    d.explained(e)
}
pub(super) fn initializers(
    module: &mut ast::Module,
    standard: &crate::standard_intrinsics::Calls,
) -> Result<crate::standard_intrinsics::Calls, Vec<Diagnostic>> {
    let mut standard = standard.clone();
    if module.constants.len() > 256 {
        return Err(vec![type_diagnostics::limit(
            "constant declarations",
            256,
            module.constants.len(),
            "R066",
            module.constants[256].span(),
        )]);
    }
    for c in &module.constants {
        let ast::Statement::Let {
            name,
            span,
            annotation,
            value,
        } = c
        else {
            return Err(vec![crate::failures::internal(
                crate::failures::Check::ConstantRepresentation,
                "R066",
                c.span(),
            )]);
        };
        let initializer = format!("$init:{name}");
        if let Some(origin) = standard
            .symbols
            .get(&(rava_source::identity::SymbolKind::Constant, name.clone()))
        {
            standard
                .initializer_origins
                .insert(initializer.clone(), origin.clone());
        }
        module.functions.push(ast::Function {
            name_span: *span,
            result_span: *span,
            name: initializer,
            span: span.join(value.span).unwrap_or(*span),
            generics: vec![],
            constraints: vec![],
            parameters: vec![],
            effects: vec![],
            effect_spans: vec![],
            effects_span: None,
            result: ast::Type::Named(Box::new(ast::NamedType {
                name: format!("$constant:{name}"),
                span: *span,
            })),
            statements: vec![
                ast::Statement::Let {
                    name: "$value".into(),
                    span: *span,
                    annotation: annotation.clone(),
                    value: value.clone(),
                },
                ast::Statement::Return(ast::Expr::new(ast::ExprKind::Name("$value".into()), *span)),
            ],
        });
    }
    Ok(standard)
}
fn target(
    t: &Target,
    globals: &BTreeSet<usize>,
    reads: &mut BTreeSet<usize>,
    calls: &mut BTreeSet<usize>,
) {
    match t {
        Target::Named(i, _) => {
            calls.insert(*i);
        }
        Target::Local(e) => expr(e, globals, reads, calls),
        Target::Primitive(_, _) | Target::Standard(_, _) | Target::Adapter(_, _) => {}
    }
}
fn expr(
    e: &Expr,
    globals: &BTreeSet<usize>,
    reads: &mut BTreeSet<usize>,
    calls: &mut BTreeSet<usize>,
) {
    match &e.kind {
        Kind::Binding(b) => {
            if globals.contains(&b.id) {
                reads.insert(b.id);
            }
        }
        Kind::Missing(_) | Kind::Literal(_) => {}
        Kind::Construct { payload, .. } => {
            if let Some(e) = payload {
                expr(e, globals, reads, calls);
            }
        }
        Kind::Record(v) => {
            for (_, e) in v {
                expr(e, globals, reads, calls);
            }
        }
        Kind::List(v) => {
            for e in v {
                expr(e, globals, reads, calls);
            }
        }
        Kind::Pair(a, b) | Kind::Binary(_, a, b) => {
            expr(a, globals, reads, calls);
            expr(b, globals, reads, calls);
        }
        Kind::Unary(_, e) | Kind::Project(e, ..) | Kind::Coerce(e) | Kind::Propagate(e, _) => {
            expr(e, globals, reads, calls)
        }
        Kind::Call {
            target: t,
            arguments,
        } => {
            target(t, globals, reads, calls);
            for (_, e) in arguments {
                expr(e, globals, reads, calls);
            }
        }
        Kind::Function {
            target: t,
            captures,
        } => {
            target(t, globals, reads, calls);
            for b in captures {
                if globals.contains(&b.id) {
                    reads.insert(b.id);
                }
            }
        }
        Kind::Conditional(a, b, c) => {
            expr(a, globals, reads, calls);
            expr(b, globals, reads, calls);
            expr(c, globals, reads, calls);
        }
        Kind::Match { subject, arms, .. } => {
            expr(subject, globals, reads, calls);
            for a in arms {
                if let Some(g) = &a.guard {
                    expr(g, globals, reads, calls);
                }
                stmts(&a.body, globals, reads, calls);
            }
        }
        Kind::Pipeline {
            initial,
            stages,
            result,
            ..
        } => {
            expr(initial, globals, reads, calls);
            for (_, e) in stages {
                expr(e, globals, reads, calls);
            }
            expr(result, globals, reads, calls);
        }
        Kind::Repeat { initial, body, .. } => {
            expr(initial, globals, reads, calls);
            stmts(body, globals, reads, calls);
        }
        Kind::Extract(e, i) => {
            expr(e, globals, reads, calls);
            if let Some(i) = i {
                expr(i, globals, reads, calls);
            }
        }
    }
}
fn stmts(
    v: &[Statement],
    globals: &BTreeSet<usize>,
    reads: &mut BTreeSet<usize>,
    calls: &mut BTreeSet<usize>,
) {
    for s in v {
        match s {
            Statement::Let(_, e)
            | Statement::Return(e)
            | Statement::Yield(e, _)
            | Statement::Perform(e) => expr(e, globals, reads, calls),
            Statement::Exit { value, .. } => {
                if let Some(e) = value {
                    expr(e, globals, reads, calls);
                }
            }
            Statement::ForEach { input, body, .. } => {
                expr(input, globals, reads, calls);
                stmts(body, globals, reads, calls);
            }
        }
    }
}
impl Checker<'_> {
    pub(super) fn initialize_constants(&mut self) -> Result<(), Diagnostic> {
        if self.globals.is_empty() {
            return Ok(());
        }
        let globals = self.globals.values().map(|b| b.id).collect();
        let mut reads = Vec::new();
        let mut calls = Vec::new();
        for f in &self.functions {
            let mut r = BTreeSet::new();
            let mut c = BTreeSet::new();
            if let Some(f) = f {
                stmts(&f.body, &globals, &mut r, &mut c);
            }
            reads.push(r);
            calls.push(c);
        }
        let mut work = 0usize;
        loop {
            let mut changed = false;
            for i in 0..reads.len() {
                for j in &calls[i] {
                    work += reads[*j].len() + 1;
                    if work > MAX_INFERENCE_WORK {
                        return Err(type_diagnostics::limit(
                            "constant dependency steps",
                            MAX_INFERENCE_WORK,
                            work,
                            "R066",
                            self.globals.values().next().unwrap().span,
                        ));
                    }
                    let dependencies = reads[*j].clone();
                    for id in dependencies {
                        changed |= reads[i].insert(id);
                    }
                }
            }
            if !changed {
                break;
            }
        }
        for (i, f) in self.functions.iter_mut().enumerate() {
            if let Some(f) = f {
                for b in self.globals.values() {
                    if reads[i].contains(&b.id) && !f.captures.iter().any(|c| c.id == b.id) {
                        f.captures.push(b.clone());
                    }
                }
            }
        }
        let by_id: BTreeMap<_, _> = self
            .globals
            .values()
            .map(|b| (b.id, b.name.clone()))
            .collect();
        let dependencies: BTreeMap<_, _> = self
            .globals
            .keys()
            .map(|name| {
                let index = self.names[&format!("$init:{name}")];
                (
                    name.clone(),
                    reads[index]
                        .iter()
                        .map(|id| by_id[id].clone())
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        fn visit(
            name: &str,
            dependencies: &BTreeMap<String, Vec<String>>,
            state: &mut BTreeMap<String, u8>,
            order: &mut Vec<String>,
            globals: &BTreeMap<String, Binding>,
            chain: &mut Vec<String>,
        ) -> Result<(), Diagnostic> {
            match state.get(name) {
                Some(2) => return Ok(()),
                Some(1) => {
                    let start = chain.iter().position(|n| n == name).unwrap();
                    let nodes = chain[start..]
                        .iter()
                        .cloned()
                        .chain(std::iter::once(name.into()))
                        .collect::<Vec<_>>();
                    let origins = nodes.iter().map(|n| globals[n].span).collect::<Vec<_>>();
                    return Err(cycle(nodes, &origins, globals[name].span));
                }
                _ => {}
            }
            state.insert(name.into(), 1);
            chain.push(name.into());
            for dependency in &dependencies[name] {
                visit(dependency, dependencies, state, order, globals, chain)?;
            }
            chain.pop();
            state.insert(name.into(), 2);
            order.push(name.into());
            Ok(())
        }
        let mut state = BTreeMap::new();
        for name in self.globals.keys() {
            visit(
                name,
                &dependencies,
                &mut state,
                &mut self.initialization,
                &self.globals,
                &mut Vec::new(),
            )?;
        }
        Ok(())
    }
}
