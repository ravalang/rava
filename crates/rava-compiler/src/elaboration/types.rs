use super::*;
use rava_source::diagnostic::Reason;
pub(super) use shape::{
    CatalogScope, ClosedEmptyProfile, FixedMember, FixedShape, RecipeArguments, RecipeDefinition,
    RecipeNode, RecipeParameters, SemanticShape, ShapeKind, ShapeMember, ShapeMembers, ShapeRoot,
    ShapeScalar, TypeRecipe, catalog_scope_workspace_bytes, closed_catalog_empty_with_work,
    semantic_shape_scoped_with_work, semantic_shape_with_work, shape_query_workspace_bytes,
    shape_recipe_workspace_bytes,
};

pub(super) struct ConstraintFailure {
    pub ty: Ty,
    pub path: Vec<String>,
    pub origin: Option<Span>,
}
type SolverChanges = Vec<(usize, Option<Ty>, Option<Vec<diagnostics::Expectation>>)>;
#[derive(Clone, Default)]
pub(super) struct Solver {
    pub(super) presentation: Option<std::sync::Arc<presentation::NamePresentation>>,
    pub(super) presentation_work: std::cell::Cell<usize>,
    variables: Vec<Option<Ty>>,
    work: usize,
    work_limit: Option<usize>,
    pub(super) expectations: Vec<diagnostics::Expectation>,
    origins: BTreeMap<usize, Vec<diagnostics::Expectation>>,
}
impl Solver {
    /// The number of type variables. A caller that only creates variables returns the solver
    /// to that state with `forget_variables_from`.
    pub(super) fn variable_count(&self) -> usize {
        self.variables.len()
    }
    pub(super) fn forget_variables_from(&mut self, count: usize) {
        self.variables.truncate(count);
    }
    pub(super) fn discard_inference_history(&mut self) {
        self.expectations = Vec::new();
        self.origins = BTreeMap::new();
    }
    pub(super) fn retained_variables(&self) -> &Vec<Option<Ty>> {
        &self.variables
    }

    #[cfg(test)]
    pub(super) fn set_retained_variables_for_test(&mut self, variables: Vec<Option<Ty>>) {
        self.variables = variables;
    }

    pub(super) fn with_presentation(
        presentation: Option<std::sync::Arc<presentation::NamePresentation>>,
    ) -> Self {
        Self {
            presentation,
            ..Default::default()
        }
    }

    pub(super) fn presentation_context(&self) -> presentation::Context<'_> {
        presentation::Context {
            names: self.presentation.as_deref(),
            work: Some(&self.presentation_work),
            checking_work: self.work,
            maximum_work: self.work_limit,
        }
    }
    pub(super) fn display_type(&self, ty: &Ty, at: Span) -> Result<String, Diagnostic> {
        presentation::Presentation::prepare(self.presentation_context(), at, &[ty], &[])?.ty(ty)
    }
    /// Charge the data copied for an isolated candidate checker before cloning it.
    pub fn clone_work(&self, remaining: usize) -> usize {
        fn tree(ty: &Ty, depth: usize, cost: &mut usize, maximum: usize) {
            if *cost >= maximum || depth >= MAX_TYPE_DEPTH {
                *cost = maximum;
                return;
            }
            *cost = cost.saturating_add(1 + std::mem::size_of::<Ty>().div_ceil(8));
            match ty {
                Ty::Named(name, args) => {
                    *cost = cost.saturating_add(name.len().div_ceil(8));
                    for ty in args {
                        if *cost >= maximum {
                            break;
                        }
                        tree(ty, depth + 1, cost, maximum);
                    }
                }
                Ty::Function(args, result, _) => {
                    tree(result, depth + 1, cost, maximum);
                    for (label, ty) in args {
                        if *cost >= maximum {
                            break;
                        }
                        *cost = cost.saturating_add(label.len().div_ceil(8));
                        tree(ty, depth + 1, cost, maximum);
                    }
                }
                Ty::Rigid { name, .. } => *cost = cost.saturating_add(name.len().div_ceil(8)),
                _ => {}
            }
        }
        let mut cost = self.variables.len().saturating_add(self.origins.len());
        for ty in self.variables.iter().flatten() {
            if cost >= remaining {
                return remaining;
            }
            tree(ty, 0, &mut cost, remaining);
        }
        for expectation in self
            .expectations
            .iter()
            .chain(self.origins.values().flatten())
        {
            if cost >= remaining {
                return remaining;
            }
            cost = cost.saturating_add(32);
            tree(&expectation.ty, 0, &mut cost, remaining);
            use diagnostics::ExpectationReason as R;
            match &expectation.reason {
                R::Return(text)
                | R::Operand(text)
                | R::Annotation(text)
                | R::Branch(text)
                | R::Condition(text)
                | R::Control(text)
                | R::QuantifierCount(text) => cost = cost.saturating_add(text.len().div_ceil(8)),
                R::Argument {
                    function: first,
                    label: second,
                }
                | R::Default {
                    function: first,
                    label: second,
                }
                | R::Field {
                    owner: first,
                    field: second,
                } => cost = cost.saturating_add((first.len() + second.len()).div_ceil(8)),
                R::RuleSubject { name, subject } | R::RulePredicate { name, subject } => {
                    cost = cost.saturating_add(name.len().div_ceil(8));
                    tree(subject, 0, &mut cost, remaining);
                }
                R::QuantifierPredicate { carrier, element } => {
                    tree(carrier, 0, &mut cost, remaining);
                    tree(element, 0, &mut cost, remaining);
                }
                R::QueryStage {
                    operation,
                    input,
                    row: (name, row),
                } => {
                    cost = cost.saturating_add((operation.len() + name.len()).div_ceil(8));
                    tree(input, 0, &mut cost, remaining);
                    tree(row, 0, &mut cost, remaining);
                }
                R::CollectionElement | R::Propagation => {}
            }
        }
        cost.min(remaining)
    }
    /// The same source-level function coercions apply to checked values and hints.
    pub fn coerce_types(
        &mut self,
        actual: &Ty,
        target: &Ty,
        span: Span,
    ) -> Result<bool, Diagnostic> {
        let a = self.resolve_checked(actual, span)?;
        let e = self.resolve_checked(target, span)?;
        let functions = match (&a, &e) {
            (Ty::Named(an, aa), Ty::Named(en, ea))
                if an == "List" && en == "List" && aa.len() == 1 && ea.len() == 1 =>
            {
                match (&aa[0], &ea[0]) {
                    (Ty::Function(ap, ar, ae), Ty::Function(ep, er, ee)) => {
                        Some((ap, ar, ae, ep, er, ee, true))
                    }
                    _ => None,
                }
            }
            (Ty::Function(ap, ar, ae), Ty::Function(ep, er, ee)) => {
                Some((ap, ar, ae, ep, er, ee, false))
            }
            _ => None,
        };
        if let Some((ap, ar, ae, ep, er, ee, list)) = functions {
            if ap.len() != ep.len() || ap.iter().zip(ep).any(|(a, e)| a.0 != e.0) {
                return Err(type_diagnostics::function_signature(
                    self.presentation_context(),
                    &e,
                    &a,
                    span,
                    "E_TYPE",
                    if list { "R058" } else { "R016" },
                ));
            }
            if ae & !ee != 0 {
                return Err(type_diagnostics::function_signature(
                    self.presentation_context(),
                    &e,
                    &a,
                    span,
                    if list { "E_TYPE" } else { "E_EFFECT" },
                    if list { "R058" } else { "R053" },
                ));
            }
            for ((_, a), (_, e)) in ap.iter().zip(ep) {
                self.unify(e, a, span)?;
            }
            self.unify(er, ar, span)?;
            return Ok(ae != ee);
        }
        self.unify(target, actual, span)?;
        Ok(false)
    }
    pub fn expectation_origin(&self, ty: &Ty) -> Option<Span> {
        if let Ty::Var(id) = ty
            && let Some(origin) = self
                .origins
                .get(id)
                .and_then(|values| values.iter().find_map(|e| e.origin))
        {
            return Some(origin);
        }
        self.expectations.iter().rev().find_map(|e| e.origin)
    }
    pub fn trial_remaining(&self) -> Option<usize> {
        self.work_limit
            .map(|limit| limit.saturating_sub(self.work()))
    }
    pub fn reserve_trial(&mut self, work: usize, span: Span) -> Result<(), Diagnostic> {
        if self.work_limit.is_some() {
            self.work = self.work.saturating_add(work.saturating_sub(1));
            self.tick(span)?;
        }
        Ok(())
    }
    pub fn limit_work(&mut self, limit: usize) {
        self.work_limit = Some(limit);
    }
    pub fn work(&self) -> usize {
        self.work.saturating_add(self.presentation_work.get())
    }
    pub fn retain_work(&mut self, work: usize) {
        self.work = self
            .work
            .max(work.saturating_sub(self.presentation_work.get()));
    }
    fn tick(&mut self, span: Span) -> Result<(), Diagnostic> {
        self.work += 1;
        if self.work() > self.work_limit.unwrap_or(MAX_INFERENCE_WORK) {
            Err(type_diagnostics::limit(
                "type-checker steps",
                self.work_limit.unwrap_or(MAX_INFERENCE_WORK),
                self.work(),
                "R015",
                span,
            ))
        } else {
            Ok(())
        }
    }
    pub fn fresh(&mut self, span: Span) -> Result<Ty, Diagnostic> {
        if self.variables.len() >= MAX_TYPE_VARIABLES {
            return Err(type_diagnostics::limit(
                "inferred type variables",
                MAX_TYPE_VARIABLES,
                self.variables.len() + 1,
                "R015",
                span,
            ));
        }
        let id = self.variables.len();
        self.variables.push(None);
        Ok(Ty::Var(id))
    }
    pub fn outer_name<'a>(&'a self, mut ty: &'a Ty) -> Option<&'a str> {
        for _ in 0..=self.variables.len() {
            match ty {
                Ty::Var(index) => ty = self.variables.get(*index)?.as_ref()?,
                Ty::Named(name, _) => return Some(name),
                _ => return None,
            }
        }
        None
    }
    pub fn check_size(&self, ty: &Ty, span: Span) -> Result<(), Diagnostic> {
        let mut work = vec![(ty, 0usize)];
        let mut nodes = 0usize;
        while let Some((ty, depth)) = work.pop() {
            nodes += 1;
            if depth >= MAX_TYPE_DEPTH || nodes > MAX_MATERIALIZED_TYPE_NODES {
                return Err(if depth >= MAX_TYPE_DEPTH {
                    type_diagnostics::limit(
                        "expanded type levels",
                        MAX_TYPE_DEPTH - 1,
                        depth,
                        "R015",
                        span,
                    )
                } else {
                    type_diagnostics::limit(
                        "expanded type nodes",
                        MAX_MATERIALIZED_TYPE_NODES,
                        nodes,
                        "R015",
                        span,
                    )
                });
            }
            match ty {
                Ty::Var(index) => {
                    if let Some(value) = self.variables[*index].as_ref() {
                        work.push((value, depth + 1));
                    }
                }
                Ty::Named(_, args) => work.extend(args.iter().map(|a| (a, depth + 1))),
                Ty::Function(args, result, _) => {
                    work.push((result, depth + 1));
                    work.extend(args.iter().map(|(_, a)| (a, depth + 1)));
                }
                _ => {}
            }
        }
        Ok(())
    }
    /// Bound the materialized type before an editor query copies its tree.
    /// The cost includes one visit plus each eight bytes of retained storage.
    pub fn resolution_cost(&self, ty: &Ty, maximum: usize) -> Option<usize> {
        fn visit(
            solver: &Solver,
            ty: &Ty,
            depth: usize,
            cost: &mut usize,
            maximum: usize,
        ) -> Option<()> {
            if depth >= MAX_TYPE_DEPTH {
                return None;
            }
            *cost = cost.checked_add(1 + std::mem::size_of::<Ty>().div_ceil(8))?;
            if *cost > maximum {
                return None;
            }
            match ty {
                Ty::Var(index) => {
                    if let Some(value) = solver.variables.get(*index)?.as_ref() {
                        visit(solver, value, depth + 1, cost, maximum)?;
                    }
                }
                Ty::Named(name, args) => {
                    *cost = cost.checked_add(name.len().div_ceil(8))?;
                    for value in args {
                        visit(solver, value, depth + 1, cost, maximum)?;
                    }
                }
                Ty::Function(args, result, _) => {
                    for (label, value) in args {
                        *cost = cost.checked_add(std::mem::size_of::<String>().div_ceil(8))?;
                        *cost = cost.checked_add(label.len().div_ceil(8))?;
                        visit(solver, value, depth + 1, cost, maximum)?;
                    }
                    visit(solver, result, depth + 1, cost, maximum)?;
                }
                Ty::Rigid { name, .. } => {
                    *cost = cost.checked_add(name.len().div_ceil(8))?;
                }
                _ => {}
            }
            (*cost <= maximum).then_some(())
        }
        let mut cost = 0;
        visit(self, ty, 0, &mut cost, maximum)?;
        Some(cost)
    }
    /// Inspect a binding's outer constructor without copying its type tree.
    pub(super) fn resolved_head<'a>(&'a self, mut ty: &'a Ty) -> Option<&'a Ty> {
        for _ in 0..MAX_TYPE_DEPTH {
            match ty {
                Ty::Var(index) => match self.variables.get(*index)?.as_ref() {
                    Some(value) => ty = value,
                    None => return Some(ty),
                },
                _ => return Some(ty),
            }
        }
        None
    }
    pub fn resolve_checked(&self, ty: &Ty, span: Span) -> Result<Ty, Diagnostic> {
        self.expand(ty, &BTreeMap::new(), span)
    }
    pub fn expand(
        &self,
        ty: &Ty,
        arguments: &BTreeMap<usize, Ty>,
        span: Span,
    ) -> Result<Ty, Diagnostic> {
        self.expand_at(ty, arguments, span, 0, &mut 0)
    }
    fn expand_at(
        &self,
        ty: &Ty,
        arguments: &BTreeMap<usize, Ty>,
        span: Span,
        depth: usize,
        nodes: &mut usize,
    ) -> Result<Ty, Diagnostic> {
        *nodes += 1;
        if depth >= MAX_TYPE_DEPTH || *nodes > MAX_MATERIALIZED_TYPE_NODES {
            return Err(if depth >= MAX_TYPE_DEPTH {
                type_diagnostics::limit(
                    "expanded type levels",
                    MAX_TYPE_DEPTH - 1,
                    depth,
                    "R015",
                    span,
                )
            } else {
                type_diagnostics::limit(
                    "expanded type nodes",
                    MAX_MATERIALIZED_TYPE_NODES,
                    *nodes,
                    "R015",
                    span,
                )
            });
        }
        Ok(match ty {
            Ty::Var(index) => match &self.variables[*index] {
                Some(value) => self.expand_at(value, arguments, span, depth + 1, nodes)?,
                None => ty.clone(),
            },
            Ty::Rigid { id, .. } => match arguments.get(id) {
                Some(value) => self.expand_at(value, &BTreeMap::new(), span, depth + 1, nodes)?,
                None => ty.clone(),
            },
            Ty::Named(name, args) => Ty::Named(
                name.clone(),
                args.iter()
                    .map(|a| self.expand_at(a, arguments, span, depth + 1, nodes))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            Ty::Function(params, result, effects) => Ty::Function(
                params
                    .iter()
                    .map(|(name, ty)| {
                        self.expand_at(ty, arguments, span, depth + 1, nodes)
                            .map(|ty| (name.clone(), ty))
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                Box::new(self.expand_at(result, arguments, span, depth + 1, nodes)?),
                *effects,
            ),
            _ => ty.clone(),
        })
    }
    fn occurs(&self, id: usize, ty: &Ty, depth: usize, span: Span) -> Result<bool, Diagnostic> {
        if depth >= MAX_TYPE_DEPTH {
            return Err(type_diagnostics::limit(
                "inferred type levels",
                MAX_TYPE_DEPTH - 1,
                depth,
                "R015",
                span,
            ));
        }
        Ok(match ty {
            Ty::Var(i) => {
                if *i == id {
                    true
                } else if let Some(t) = &self.variables[*i] {
                    self.occurs(id, t, depth + 1, span)?
                } else {
                    false
                }
            }
            Ty::Named(_, args) => {
                let mut found = false;
                for a in args {
                    found |= self.occurs(id, a, depth + 1, span)?;
                }
                found
            }
            Ty::Function(args, result, _) => {
                let mut found = self.occurs(id, result, depth + 1, span)?;
                for (_, a) in args {
                    found |= self.occurs(id, a, depth + 1, span)?;
                }
                found
            }
            _ => false,
        })
    }
    pub fn unify(&mut self, left: &Ty, right: &Ty, span: Span) -> Result<(), Diagnostic> {
        let mut changes = Vec::new();
        let result = self.unify_at(left, right, span, 0, &mut changes, &mut Vec::new());
        if result.is_err() {
            for (index, previous, origin) in changes.into_iter().rev() {
                self.variables[index] = previous;
                if let Some(origin) = origin {
                    self.origins.insert(index, origin);
                } else {
                    self.origins.remove(&index);
                }
            }
        }
        result
    }
    fn unify_at(
        &mut self,
        left: &Ty,
        right: &Ty,
        span: Span,
        depth: usize,
        changes: &mut SolverChanges,
        path: &mut Vec<String>,
    ) -> Result<(), Diagnostic> {
        self.tick(span)?;
        if depth >= MAX_TYPE_DEPTH {
            return Err(type_diagnostics::limit(
                "type levels",
                MAX_TYPE_DEPTH - 1,
                depth,
                "R015",
                span,
            ));
        }
        let a = self.resolve_checked(left, span)?;
        let b = self.resolve_checked(right, span)?;
        if a == b || a == Ty::Never || b == Ty::Never {
            return Ok(());
        }
        match (&a, &b) {
            (Ty::Var(i), other) | (other, Ty::Var(i)) => {
                if self.occurs(*i, other, 0, span)? {
                    return Err(type_diagnostics::recursive_type(
                        self.presentation_context(),
                        other,
                        span,
                    ));
                }
                changes.push((
                    *i,
                    self.variables[*i].replace(other.clone()),
                    self.origins.insert(
                        *i,
                        self.expectations.iter().rev().take(4).cloned().collect(),
                    ),
                ));
                Ok(())
            }
            (Ty::Named(n, aa), Ty::Named(m, bb)) if n == m && aa.len() == bb.len() => {
                for (index, (a, b)) in aa.iter().zip(bb).enumerate() {
                    let p = presentation::Presentation::prepare(
                        self.presentation_context(),
                        span,
                        &[],
                        &[n],
                    )?;
                    let name = p.name(n)?;
                    path.push(p.text(format_args!("{name} type argument {}", index + 1))?);
                    drop(p);
                    let result = self.unify_at(a, b, span, depth + 1, changes, path);
                    path.pop();
                    result?;
                }
                Ok(())
            }
            (Ty::Function(aa, ar, ae), Ty::Function(bb, br, be))
                if ae == be
                    && aa.len() == bb.len()
                    && aa.iter().zip(bb).all(|(a, b)| a.0 == b.0) =>
            {
                for ((_, a), (_, b)) in aa.iter().zip(bb) {
                    path.push("function argument".into());
                    let result = self.unify_at(a, b, span, depth + 1, changes, path);
                    path.pop();
                    result?;
                }
                path.push("function result".into());
                let result = self.unify_at(ar, br, span, depth + 1, changes, path);
                path.pop();
                result
            }
            _ => {
                let mut origins = Vec::new();
                for ty in [left, right] {
                    if let Ty::Var(id) = ty
                        && let Some(previous) = self.origins.get(id)
                    {
                        origins.extend(previous.iter().cloned());
                    }
                }
                // The innermost expectation is the one that failed. The ones around it, from
                // enclosing calls and branches, restate the same mistake and are left out.
                origins.extend(self.expectations.last().cloned());
                for origin in &mut origins {
                    origin.ty = self.resolve_checked(&origin.ty, span)?;
                }
                Err(diagnostics::type_mismatch(
                    self.presentation_context(),
                    &a,
                    &b,
                    span,
                    &origins,
                    path,
                ))
            }
        }
    }
    pub fn determined(&self, ty: &Ty, span: Span) -> Result<(), Diagnostic> {
        fn check(
            presentation: presentation::Context<'_>,
            ty: &Ty,
            root: &Ty,
            depth: usize,
            span: Span,
            path: &mut Vec<String>,
        ) -> Result<(), Diagnostic> {
            if depth >= MAX_TYPE_DEPTH {
                return Err(type_diagnostics::limit(
                    "inferred type levels",
                    MAX_TYPE_DEPTH - 1,
                    depth,
                    "R015",
                    span,
                ));
            }
            match ty {
                Ty::Var(_) => {
                    return Err(type_diagnostics::undetermined(
                        presentation,
                        root,
                        path,
                        span,
                    ));
                }
                Ty::Named(name, args) => {
                    for (i, arg) in args.iter().enumerate() {
                        let p =
                            presentation::Presentation::prepare(presentation, span, &[], &[name])?;
                        let name = p.name(name)?;
                        path.push(p.text(format_args!("{name} type argument {}", i + 1))?);
                        check(presentation, arg, root, depth + 1, span, path)?;
                        path.pop();
                    }
                }
                Ty::Function(args, result, _) => {
                    for (label, arg) in args {
                        path.push(format!("`{label}:` parameter"));
                        check(presentation, arg, root, depth + 1, span, path)?;
                        path.pop();
                    }
                    path.push("function result".into());
                    check(presentation, result, root, depth + 1, span, path)?;
                    path.pop();
                }
                _ => {}
            }
            Ok(())
        }
        let resolved = self.resolve_checked(ty, span)?;
        check(
            self.presentation_context(),
            &resolved,
            &resolved,
            0,
            span,
            &mut Vec::new(),
        )
    }
}
impl Checker<'_> {
    pub(super) fn resolve_type(
        &self,
        ty: &ast::Type,
        parameters: &BTreeMap<String, Ty>,
    ) -> Result<Ty, Diagnostic> {
        self.resolve_type_at(ty, parameters, &mut Vec::new(), 0)
    }
    fn resolve_type_at(
        &self,
        ty: &ast::Type,
        parameters: &BTreeMap<String, Ty>,
        aliases: &mut Vec<String>,
        depth: usize,
    ) -> Result<Ty, Diagnostic> {
        let result = self.resolve_type_unchecked(ty, parameters, aliases, depth)?;
        let span = match ty {
            ast::Type::Named(n) => Some(n.span),
            ast::Type::Applied(n) => Some(n.span),
            ast::Type::Function(f) => Some(f.span),
            _ => None,
        };
        if let Some(span) = span {
            self.solver.check_size(&result, span)?;
        }
        match ty {
            ast::Type::Named(n) => self.type_origin(&n.name, n.span, parameters)?,
            ast::Type::Applied(n) => self.type_origin(&n.name, n.span, parameters)?,
            ast::Type::Function(f) => self.type_origin("Function", f.span, parameters)?,
            _ => {}
        }
        Ok(result)
    }
    fn resolve_type_unchecked(
        &self,
        ty: &ast::Type,
        parameters: &BTreeMap<String, Ty>,
        aliases: &mut Vec<String>,
        depth: usize,
    ) -> Result<Ty, Diagnostic> {
        let resolve = |t: &ast::Type, aliases: &mut Vec<String>| {
            self.resolve_type_at(t, parameters, aliases, depth + 1)
        };
        match ty {
            ast::Type::Int => Ok(Ty::Int),
            ast::Type::Number => Ok(Ty::Number),
            ast::Type::String => Ok(Ty::String),
            ast::Type::Bool => Ok(Ty::Bool),
            ast::Type::Unit => Ok(Ty::Unit),
            ast::Type::Function(f) => {
                if depth >= MAX_TYPE_DEPTH {
                    return Err(type_diagnostics::limit(
                        "function-type levels",
                        MAX_TYPE_DEPTH - 1,
                        depth,
                        "R014",
                        f.span,
                    ));
                }
                let mut labels = BTreeMap::new();
                let mut args = Vec::new();
                for (index, (label, ty)) in f.parameters.iter().enumerate() {
                    let at = f.parameter_spans.get(index).copied().unwrap_or(f.span);
                    if let Some(previous) = labels.insert(label, at) {
                        return Err(type_diagnostics::duplicate(
                            self.presentation_context(),
                            label,
                            "function-type label",
                            at,
                            Some(previous),
                            "E_LABEL",
                            "R016",
                        ));
                    }
                    args.push((label.clone(), resolve(ty, aliases)?));
                }
                Ok(Ty::Function(
                    args,
                    Box::new(resolve(&f.result, aliases)?),
                    effects(self, &f.effects, &f.effect_spans, f.span)?,
                ))
            }
            ast::Type::Named(n) if n.name.starts_with("$constant:") => self
                .globals
                .get(&n.name[10..])
                .map(|b| b.ty.clone())
                .ok_or_else(|| {
                    crate::failures::internal(
                        crate::failures::Check::MissingConstantType,
                        "R066",
                        n.span,
                    )
                }),
            ast::Type::Named(n) => {
                self.named_type(&n.name, &[], n.span, parameters, aliases, depth)
            }
            ast::Type::Applied(n) => {
                self.named_type(&n.name, &n.arguments, n.span, parameters, aliases, depth)
            }
        }
    }
    fn named_type(
        &self,
        name: &str,
        args: &[ast::Type],
        span: Span,
        parameters: &BTreeMap<String, Ty>,
        aliases: &mut Vec<String>,
        depth: usize,
    ) -> Result<Ty, Diagnostic> {
        if !parameters.contains_key(name)
            && let Some(error) = self.invalid_types.get(name)
        {
            return Err(error.clone());
        }
        if depth >= MAX_TYPE_DEPTH {
            return Err(type_diagnostics::limit(
                "type expansion levels",
                MAX_TYPE_DEPTH - 1,
                depth,
                "R014",
                span,
            ));
        }
        let name = if let Some(core) = name.strip_prefix("Core.") {
            if !rava_core::reserved_type_name(core)
                && builtin_arity(core).is_none()
                && crate::catalog::deferred_type(core).is_none()
            {
                return Err(self.unknown_type(name, span, parameters));
            }
            core
        } else {
            name
        };
        if args.is_empty() {
            match name {
                "Int" => return Ok(Ty::Int),
                "Number" => return Ok(Ty::Number),
                "String" => return Ok(Ty::String),
                "Bool" => return Ok(Ty::Bool),
                "Unit" => return Ok(Ty::Unit),
                _ => {}
            }
        }
        if let Some(milestone) = crate::catalog::deferred_type(name) {
            return Err(crate::failures::unavailable(
                name,
                "type",
                milestone,
                "E_UNAVAILABLE",
                span,
            ));
        }
        if let Some(parameter) = parameters.get(name) {
            if !args.is_empty() {
                return Err(self.type_arity(name, 0, args.len(), span));
            }
            return Ok(parameter.clone());
        }
        if crate::standard_intrinsics::carrier_of(name).is_some()
            && self.standard_intrinsics.declarations.contains_key(name)
        {
            if !args.is_empty() {
                return Err(self.type_arity(name, 0, args.len(), span));
            }
            return Ok(Ty::named(name, vec![]));
        }
        if let Some(alias) = self.aliases.get(name) {
            if !args.is_empty() {
                return Err(self.type_arity(name, 0, args.len(), span));
            }
            if aliases.iter().any(|a| a == name) {
                return Err(type_diagnostics::alias_cycle(
                    self.presentation_context(),
                    name,
                    aliases,
                    &self.aliases,
                    span,
                ));
            }
            aliases.push(name.into());
            let result = self.resolve_type_at(&alias.target, &BTreeMap::new(), aliases, depth + 1);
            aliases.pop();
            return result;
        }
        if let Some(alias) = self.imported_headers.alias(name) {
            if args.len() != alias.parameters.len() {
                return Err(self.type_arity(name, alias.parameters.len(), args.len(), span));
            }
            let arguments = args
                .iter()
                .map(|ty| self.resolve_type_at(ty, parameters, aliases, depth + 1))
                .collect::<Result<Vec<_>, _>>()?;
            let substitution = alias.parameters.iter().copied().zip(arguments).collect();
            return self.solver.expand(&alias.target, &substitution, span);
        }
        let arity = if let Some(concept) = self.checked_concept(name) {
            concept.parameters.len()
        } else if let Some(n) = builtin_arity(name) {
            n
        } else {
            self.declarations
                .get(name)
                .map(|d| d.generics().len())
                .ok_or_else(|| self.unknown_type(name, span, parameters))?
        };
        if args.len() != arity {
            return Err(self.type_arity(name, arity, args.len(), span));
        }
        let args: Vec<Ty> = args
            .iter()
            .map(|t| self.resolve_type_at(t, parameters, aliases, depth + 1))
            .collect::<Result<_, _>>()?;
        let name = if let Some(rule) = name.strip_prefix("$Validated:") {
            let rule = self
                .module
                .domain
                .as_ref()
                .and_then(|domain| rule.strip_prefix(&(domain.clone() + ".")))
                .unwrap_or(rule);
            if !self
                .module
                .rules
                .iter()
                .any(|declaration| declaration.name == rule)
                && self.rule_subject(rule).is_none()
            {
                return Err(self.name_problem(
                    Reason::UnknownRule,
                    "E_VOCABULARY",
                    rule,
                    span,
                    self.module.rules.iter().map(|decl| {
                        resolution_diagnostics::Candidate::value(
                            &decl.name,
                            None,
                            Some(decl.name_span),
                        )
                    }),
                ));
            }
            format!("$Validated:{rule}")
        } else {
            name.into()
        };
        let ty = Ty::Named(name.clone(), args);
        if matches!(name.as_str(), "Set" | "Dictionary") || name.starts_with("$Validated:") {
            let mut requests = self.narrative_type_requests.borrow_mut();
            if requests.len() >= MAX_TYPE_VARIABLES {
                return Err(type_diagnostics::limit(
                    "type-contract requests",
                    MAX_TYPE_VARIABLES,
                    requests.len() + 1,
                    "R015",
                    span,
                ));
            }
            requests.push((ty.clone(), span));
        }
        Ok(ty)
    }
    pub(super) fn nominal_parameters(&self, name: &str, args: &[Ty]) -> BTreeMap<String, Ty> {
        self.declarations
            .get(name)
            .map(|d| {
                d.generics()
                    .iter()
                    .zip(args)
                    .map(|(p, t)| (p.name.clone(), t.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }
    /// Source access observes module privacy; representation/ownership queries use `fields`.
    pub(super) fn source_fields(
        &self,
        ty: &Ty,
        span: Span,
    ) -> Result<Vec<(String, Ty, Span)>, Diagnostic> {
        self.filter_source_fields(ty, span)
    }

    pub(super) fn fields(
        &self,
        ty: &Ty,
        span: Span,
    ) -> Result<Vec<(String, Ty, Span)>, Diagnostic> {
        let ty = self.solver.resolve_checked(ty, span)?;
        let Ty::Named(name, args) = &ty else {
            return Err(self.no_fields(&ty, span));
        };
        if let Some(concept) = self.checked_concept(name) {
            if args.len() != concept.parameters.len() {
                return Err(self.type_arity(name, concept.parameters.len(), args.len(), span));
            }
            let concepts::CheckedMembers::Record(fields) = &concept.members else {
                return Err(self.no_fields(&ty, span));
            };
            let parameters = concept
                .parameters
                .iter()
                .copied()
                .zip(args.iter().cloned())
                .collect();
            return fields
                .iter()
                .map(|field| {
                    self.solver
                        .expand(&field.ty, &parameters, span)
                        .map(|ty| (field.name.clone(), ty, field.source))
                })
                .collect();
        }
        if !self.declarations.contains_key(name)
            && self
                .standard_intrinsics
                .declarations
                .get(name)
                .is_some_and(|origin| {
                    matches!(
                        origin.key.kind,
                        rava_source::identity::SymbolKind::Record
                            | rava_source::identity::SymbolKind::Variant
                    )
                })
        {
            return Err(interface_concepts::reference_failure(
                name,
                "An imported nominal needs its complete installed checked layout.",
                span,
            ));
        }
        if let Some(fields) = resources::fields(name, args, false) {
            return Ok(fields.into_iter().map(|(n, t)| (n, t, span)).collect());
        }
        if let Some(fields) = narrative::builtin_fields(name, args) {
            return Ok(fields
                .into_iter()
                .map(|(name, ty)| (name.into(), ty, span))
                .collect());
        }
        if let Some(shape) = shape::basic::ordinary(name)
            && shape.kind == ShapeKind::Record
        {
            return Ok(shape
                .fields(args)
                .into_iter()
                .map(|(name, ty)| (name.into(), ty, span))
                .collect());
        }
        let Some(Declaration::Record(r)) = self.declarations.get(name) else {
            return Err(self.no_fields(&ty, span));
        };
        let parameters = self.nominal_parameters(name, args);
        r.fields
            .iter()
            .map(|f| {
                Ok((
                    f.name.clone(),
                    self.resolve_type(&f.ty, &parameters)?,
                    f.span,
                ))
            })
            .collect()
    }
    pub(super) fn cases(
        &self,
        ty: &Ty,
        span: Span,
    ) -> Result<Vec<(String, Option<Ty>)>, Diagnostic> {
        let ty = self.solver.resolve_checked(ty, span)?;
        let Ty::Named(name, args) = &ty else {
            return Err(type_diagnostics::variant_required(
                self.presentation_context(),
                &ty,
                span,
            ));
        };
        if let Some(concept) = self.checked_concept(name) {
            if args.len() != concept.parameters.len() {
                return Err(self.type_arity(name, concept.parameters.len(), args.len(), span));
            }
            let concepts::CheckedMembers::Variant(cases) = &concept.members else {
                return Err(type_diagnostics::variant_required(
                    self.presentation_context(),
                    &ty,
                    span,
                ));
            };
            let parameters = concept
                .parameters
                .iter()
                .copied()
                .zip(args.iter().cloned())
                .collect();
            return cases
                .iter()
                .map(|(name, payload, _)| {
                    payload
                        .as_ref()
                        .map(|ty| self.solver.expand(ty, &parameters, span))
                        .transpose()
                        .map(|payload| (name.clone(), payload))
                })
                .collect();
        }
        if !self.declarations.contains_key(name)
            && self
                .standard_intrinsics
                .declarations
                .get(name)
                .is_some_and(|origin| {
                    matches!(
                        origin.key.kind,
                        rava_source::identity::SymbolKind::Record
                            | rava_source::identity::SymbolKind::Variant
                    )
                })
        {
            return Err(interface_concepts::reference_failure(
                name,
                "An imported nominal needs its complete installed checked layout.",
                span,
            ));
        }
        if let Some(cases) = tree::cases(name) {
            return Ok(cases);
        }
        if let Some(cases) = resources::cases(name, args) {
            return Ok(cases);
        }
        if let Some(shape) = shape::basic::ordinary(name)
            && shape.kind == ShapeKind::Variant
        {
            return Ok(shape.cases(args, Some(&ty)));
        }
        let Some(Declaration::Variant(v)) = self.declarations.get(name) else {
            return Err(type_diagnostics::variant_required(
                self.presentation_context(),
                &ty,
                span,
            ));
        };
        let env = self.nominal_parameters(name, args);
        let cases = v
            .cases
            .iter()
            .map(|case| {
                Ok((
                    case.name.clone(),
                    case.payload
                        .as_ref()
                        .map(|payload| self.resolve_type(payload, &env))
                        .transpose()?,
                ))
            })
            .collect::<Result<_, Diagnostic>>()?;
        Ok(cases)
    }
    pub(super) fn constructor(
        &mut self,
        name: &str,
        span: Span,
    ) -> Result<(Ty, usize), Diagnostic> {
        let original_name = name;
        let name = if let Some(core) = name.strip_prefix("Core.") {
            let owner = core
                .rsplit_once('.')
                .map(|(owner, _)| owner)
                .unwrap_or(core);
            if !rava_core::reserved_type_name(owner) && builtin_arity(owner).is_none() {
                return Err(self.constructor_problem(original_name, span, false));
            }
            core
        } else {
            name
        };
        if let Some((owner, case)) = name.rsplit_once('.')
            && (self.aliases.contains_key(owner) || self.imported_headers.alias(owner).is_some())
        {
            let alias_span = self
                .aliases
                .get(owner)
                .map(|alias| alias.name_span)
                .or_else(|| {
                    self.imported_headers
                        .alias(owner)
                        .map(|alias| alias.original.name_span)
                });
            let ty = self.named_type(owner, &[], span, &BTreeMap::new(), &mut Vec::new(), 0)?;
            let cases = self.source_cases(&ty, span)?;
            let index = cases
                .iter()
                .position(|(name, _)| name == case)
                .ok_or_else(|| {
                    let p = presentation::rendered!(self.presentation(span, &[], &[owner]));
                    let requested = presentation::rendered!(p.text(format_args!(
                        "{}.{case}",
                        presentation::rendered!(p.name(owner))
                    )));
                    self.name_problem(
                        rava_source::diagnostic::Reason::UnknownConstructor,
                        "E_SCOPE",
                        &requested,
                        span,
                        cases.iter().map(|(case, payload)| {
                            resolution_diagnostics::Candidate::case(
                                owner,
                                case,
                                payload.as_ref(),
                                alias_span,
                            )
                        }),
                    )
                })?;
            return Ok((ty, index));
        }
        let (owner, case) = match name {
            "present" => ("Option".to_owned(), 0),
            "absent" => ("Option".to_owned(), 1),
            "perfect" => ("Outcome".to_owned(), 0),
            "imperfect" => ("Outcome".to_owned(), 1),
            _ => match self.constructors.get(name).map(Vec::as_slice) {
                Some([single]) => single.clone(),
                Some(_) => {
                    return Err(self.constructor_problem(original_name, span, true));
                }
                None => {
                    return Err(self.constructor_problem(original_name, span, false));
                }
            },
        };
        let arity = self
            .checked_concept(&owner)
            .map(|concept| concept.parameters.len())
            .or_else(|| builtin_arity(&owner))
            .or_else(|| {
                self.declarations
                    .get(&owner)
                    .map(|declaration| declaration.generics().len())
            })
            .ok_or_else(|| self.constructor_problem(original_name, span, false))?;
        let mut args = Vec::new();
        for _ in 0..arity {
            args.push(self.solver.fresh(span)?);
        }
        let ty = Ty::Named(owner, args);
        self.source_access(&ty, concepts::SourceAccess::Cases, span)?;
        Ok((ty, case))
    }
    pub(super) fn require(&mut self, ty: Ty, requirement: Requirement, span: Span) {
        self.require_for(
            ty,
            requirement,
            span,
            "this operation",
            self.solver.expectations.last().and_then(|e| e.origin),
        );
    }
    pub(super) fn require_for(
        &mut self,
        ty: Ty,
        requirement: Requirement,
        span: Span,
        operation: &str,
        origin: Option<Span>,
    ) {
        self.requirements.push(TypeRequirement {
            ty,
            requirement,
            span,
            operation: operation.into(),
            origin,
            context: None,
        });
    }
    pub(super) fn constraint_failure(
        &self,
        ty: &Ty,
        requirement: Requirement,
        seen: &mut BTreeSet<Ty>,
        depth: usize,
        span: Span,
    ) -> Result<Option<ConstraintFailure>, Diagnostic> {
        if depth >= MAX_TYPE_DEPTH {
            return Err(type_diagnostics::limit(
                "constraint expansion levels",
                MAX_TYPE_DEPTH - 1,
                depth,
                "R015",
                span,
            ));
        }
        let ty = self.solver.resolve_checked(ty, span)?;
        if requirement == Requirement::Collection {
            return Ok((!matches!(&ty,Ty::Named(name,_) if matches!(name.as_str(),"List"|"Set"|"Dictionary"))).then(|| ConstraintFailure { ty, path: vec![], origin: None }));
        }
        if !seen.insert(ty.clone()) {
            return Ok(None);
        }
        let supported = match &ty {
            Ty::Var(_) => {
                self.solver.determined(&ty, span)?;
                false
            }
            Ty::Rigid { id, .. } => match self.rigid_requirements.get(id) {
                Some(Requirement::Order) => !requirement.arithmetic(),
                Some(Requirement::Equality) => requirement == Requirement::Equality,
                _ => false,
            },
            Ty::Int | Ty::Number => true,
            Ty::String => !requirement.arithmetic(),
            Ty::Bool | Ty::Unit => requirement == Requirement::Equality,
            Ty::Never => false,
            Ty::Function(..) => false,
            Ty::Named(name, args) => {
                if let Some(carrier) = crate::standard_intrinsics::carrier_of(name) {
                    carrier.equality && requirement == Requirement::Equality
                } else if rava_core::resources::shape(name).is_some_and(|s| s.kind == "opaque") {
                    if ["Duration", "Instant"].contains(&name.as_str()) {
                        !requirement.arithmetic()
                    } else {
                        [
                            "Bytes",
                            "RelativePath",
                            "CivilTime",
                            "Html",
                            "Markdown",
                            "Ui",
                            "SafeUrl",
                        ]
                        .contains(&name.as_str())
                            && requirement == Requirement::Equality
                    }
                } else if name == "Nat" {
                    requirement != Requirement::Numeric
                } else if ["Index", "Position"].contains(&name.as_str()) {
                    !requirement.arithmetic()
                } else if requirement.arithmetic() {
                    false
                } else if requirement == Requirement::Order {
                    matches!(name.as_str(), "ArithmeticIssue" | "RangeIssue")
                        || self.checked_concept(name).is_some_and(|concept| matches!(&concept.members, concepts::CheckedMembers::Variant(cases) if cases.iter().all(|(_, payload, _)| payload.is_none())))
                        || matches!(self.declarations.get(name),Some(Declaration::Variant(v)) if v.cases.iter().all(|c|c.payload.is_none()))
                } else {
                    let members: Vec<(String, Ty, Option<Span>)> = match name.as_str() {
                        "Option" | "List" | "Outcome" | "Pair" => args
                            .iter()
                            .enumerate()
                            .map(|(i, ty)| {
                                let role = match (name.as_str(), i) {
                                    ("Option", _) => "present value",
                                    ("List", _) => "element",
                                    ("Outcome", 0) => "perfect value",
                                    ("Outcome", _) => "imperfect reason",
                                    ("Pair", 0) => "first value",
                                    _ => "second value",
                                };
                                (role.into(), ty.clone(), None)
                            })
                            .collect(),
                        "ArithmeticIssue" | "RangeIssue" | "AssessmentIssue" => Vec::new(),
                        name if resources::cases(name, args).is_some() => {
                            resources::cases(name, args)
                                .unwrap()
                                .into_iter()
                                .filter_map(|(case, ty)| {
                                    ty.map(|ty| (format!("payload of `{case}`"), ty, None))
                                })
                                .collect()
                        }
                        name if resources::fields(name, args, false).is_some() => {
                            resources::fields(name, args, false)
                                .unwrap()
                                .into_iter()
                                .map(|(field, ty)| (format!("field `{field}`"), ty, None))
                                .collect()
                        }
                        name if tree::cases(name).is_some() => tree::cases(name)
                            .unwrap()
                            .into_iter()
                            .filter_map(|(case, ty)| {
                                ty.map(|ty| (format!("payload of `{case}`"), ty, None))
                            })
                            .collect(),
                        name if narrative::builtin_fields(name, args).is_some() => {
                            narrative::builtin_fields(name, args)
                                .unwrap()
                                .into_iter()
                                .map(|(field, ty)| (format!("field `{field}`"), ty, None))
                                .collect()
                        }
                        _ => match self.declarations.get(name) {
                            Some(Declaration::Record(_)) => self
                                .fields(&ty, span)?
                                .into_iter()
                                .map(|(field, ty, origin)| {
                                    (format!("field `{field}`"), ty, Some(origin))
                                })
                                .collect(),
                            Some(Declaration::Variant(declaration)) => self
                                .cases(&ty, span)?
                                .into_iter()
                                .filter_map(|(case, ty)| {
                                    ty.map(|ty| {
                                        let origin = declaration
                                            .cases
                                            .iter()
                                            .find(|c| c.name == case)
                                            .and_then(|c| c.payload.as_ref())
                                            .and_then(diagnostics::type_span);
                                        (format!("payload of `{case}`"), ty, origin)
                                    })
                                })
                                .collect(),
                            _ if self.checked_concept(name).is_some() => {
                                let concept = self.checked_concept(name).expect("checked above");
                                match &concept.members {
                                    concepts::CheckedMembers::Record(_) => self
                                        .fields(&ty, span)?
                                        .into_iter()
                                        .map(|(field, ty, origin)| {
                                            (format!("field `{field}`"), ty, Some(origin))
                                        })
                                        .collect(),
                                    concepts::CheckedMembers::Variant(cases) => self
                                        .cases(&ty, span)?
                                        .into_iter()
                                        .filter_map(|(case, ty)| {
                                            ty.map(|ty| {
                                                let origin = cases
                                                    .iter()
                                                    .find(|(name, _, _)| *name == case)
                                                    .map(|(_, _, span)| *span);
                                                (format!("payload of `{case}`"), ty, origin)
                                            })
                                        })
                                        .collect(),
                                }
                            }
                            _ => {
                                return Ok(Some(ConstraintFailure {
                                    ty,
                                    path: vec![],
                                    origin: None,
                                }));
                            }
                        },
                    };
                    let mut first_failure = None;
                    for (component, member, origin) in members {
                        if let Some(mut failure) =
                            self.constraint_failure(&member, requirement, seen, depth + 1, span)?
                        {
                            failure.path.insert(0, component);
                            failure.origin = failure.origin.or(origin);
                            if first_failure.is_none() {
                                first_failure = Some(failure);
                            }
                        }
                    }
                    return Ok(first_failure);
                }
            }
        };
        Ok((!supported).then(|| ConstraintFailure {
            ty,
            path: vec![],
            origin: None,
        }))
    }
    pub(super) fn check_requirements(&self) -> Result<(), Diagnostic> {
        for required in &self.requirements {
            self.check_requirement(required)?;
        }
        self.check_inferred_comparison_safety()
    }
    pub(super) fn check_requirement(&self, required: &TypeRequirement) -> Result<(), Diagnostic> {
        let TypeRequirement {
            ty,
            requirement,
            span,
            operation,
            origin,
            context,
        } = required;
        let failure = if matches!(requirement, Requirement::Equality | Requirement::Order) {
            self.comparison_failure(ty, *requirement, *span)?
        } else {
            self.constraint_failure(ty, *requirement, &mut BTreeSet::new(), 0, *span)?
        };
        if let Some(failure) = failure {
            let mut diagnostic = type_diagnostics::constraint(
                self.presentation_context(),
                &self.solver.resolve_checked(ty, *span)?,
                *requirement,
                *span,
                *origin,
                Some(operation),
                &failure,
            );
            if let Some((fact, at)) = context {
                narrative_diagnostics::context(
                    self.presentation_context(),
                    &mut diagnostic,
                    fact.clone(),
                    *at,
                )?;
            }
            return Err(diagnostic);
        }
        Ok(())
    }
}

#[cfg(test)]
mod materialization_tests {
    use super::*;
    fn span() -> Span {
        rava_source::SourceStore::default()
            .add(
                "type-expansion.rava",
                b"",
                rava_source::SourceLimit::default(),
            )
            .unwrap()
            .span(0..0)
            .unwrap()
    }
    fn pair_tree(depth: usize, leaf: Ty) -> Ty {
        let mut ty = leaf;
        for _ in 0..depth {
            ty = Ty::pair(ty.clone(), ty);
        }
        ty
    }
    #[test]
    fn type_copy_cost_includes_each_empty_function_label_header() {
        let solver = Solver::default();
        let ty = Ty::Function(
            (0..128).map(|_| (String::new(), Ty::Int)).collect(),
            Box::new(Ty::Unit),
            0,
        );
        let cost = solver.resolution_cost(&ty, usize::MAX).unwrap();
        let minimum = 2 * std::mem::size_of::<Ty>() + 128 * std::mem::size_of::<(String, Ty)>();
        assert!(cost * 8 >= minimum, "{cost} units omit parameter storage");
        assert_eq!(solver.resolution_cost(&ty, cost), Some(cost));
        assert_eq!(solver.resolution_cost(&ty, cost - 1), None);
    }
    #[test]
    fn substitution_limits_apply_before_child_materialization() {
        let solver = Solver::default();
        let template = pair_tree(8, Ty::rigid(0, "T"));
        let replacement = pair_tree(8, Ty::Int);
        let error = solver
            .expand(&template, &BTreeMap::from([(0, replacement)]), span())
            .unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
    }
    #[test]
    fn failed_nested_constraints_restore_bindings_and_keep_the_failure_evidence() {
        let mut solver = Solver::default();
        let unknown = solver.fresh(span()).unwrap();
        solver.expectations.push(diagnostics::Expectation::returns(
            Ty::pair(Ty::Int, Ty::String),
            "read",
            span(),
        ));
        let before = solver.work();
        let error = solver
            .unify(
                &Ty::pair(unknown.clone(), Ty::String),
                &Ty::pair(Ty::Int, Ty::Bool),
                span(),
            )
            .unwrap_err();
        assert_eq!(solver.resolve_checked(&unknown, span()).unwrap(), unknown);
        assert!(solver.origins.is_empty());
        assert!(solver.work() > before);
        assert_eq!(
            error.explanation.as_ref().unwrap().reason,
            rava_source::diagnostic::Reason::TypeMismatch
        );
        assert!(error.notes.iter().any(|n| n.contains("type argument 2")));
        solver.unify(&unknown, &Ty::Bool, span()).unwrap();
        assert_eq!(solver.resolve_checked(&unknown, span()).unwrap(), Ty::Bool);
    }
    #[test]
    fn substitution_preserves_single_step_rigid_identity() {
        let solver = Solver::default();
        let result = solver
            .expand(
                &Ty::rigid(0, "T"),
                &BTreeMap::from([(0, Ty::rigid(1, "U")), (1, Ty::Int)]),
                span(),
            )
            .unwrap();
        assert_eq!(result, Ty::rigid(1, "U"));
    }
    #[test]
    fn recursive_inference_keeps_the_occurrence_and_restores_the_variable() {
        let mut solver = Solver::default();
        let variable = solver.fresh(span()).unwrap();
        let error = solver
            .unify(&variable, &Ty::list(variable.clone()), span())
            .unwrap_err();
        let e = error.explanation.unwrap();
        assert_eq!(e.reason, Reason::RecursiveType);
        e.validate().unwrap();
        assert_eq!(solver.resolve_checked(&variable, span()).unwrap(), variable);
        solver.unify(&variable, &Ty::Int, span()).unwrap();
    }
    #[test]
    fn asking_for_cases_requires_a_variant_and_retains_the_actual_type() {
        let source = rava_source::SourceStore::default()
            .add("cases.rava", b"", rava_source::SourceLimit::default())
            .unwrap();
        let module = ast::parse(&source).unwrap();
        let checker = Checker::new(&module).unwrap();
        let d = checker
            .cases(&Ty::Int, source.span(0..0).unwrap())
            .unwrap_err();
        let e = d.explanation.unwrap();
        assert_eq!(e.reason, Reason::VariantRequired);
        e.validate().unwrap();
        assert!(
            e.facts
                .iter()
                .any(|f| f.value == rava_source::diagnostic::FactValue::ActualType("Int".into()))
        );
    }
    #[test]
    fn unresolved_shared_variable_graphs_are_bounded() {
        let mut solver = Solver::default();
        let mut value = solver.fresh(span()).unwrap();
        solver.unify(&value, &Ty::Int, span()).unwrap();
        for _ in 0..10 {
            let next = solver.fresh(span()).unwrap();
            solver
                .unify(&next, &Ty::pair(value.clone(), value), span())
                .unwrap();
            value = next;
        }
        assert!(solver.resolve_checked(&value, span()).is_ok());
        assert!(
            solver
                .expand(
                    &pair_tree(8, Ty::rigid(0, "T")),
                    &BTreeMap::from([(0, value)]),
                    span()
                )
                .is_err()
        );
    }
}

mod shape;

#[cfg(test)]
pub(super) use shape::published_closed_empty;
