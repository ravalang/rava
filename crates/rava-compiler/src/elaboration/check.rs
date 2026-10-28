use super::*;
use rava_source::diagnostic::{Explanation, FactValue, Reason};
mod coverage;
mod determined;
mod expressions;
#[cfg(test)]
mod record_frame_tests;
mod statements;
type CheckedArguments = (Vec<(String, Expr)>, BTreeSet<Exit>);

impl<'a> Checker<'a> {
    pub(super) fn new(module: &'a ast::Module) -> Result<Self, Diagnostic> {
        Self::with_options(module, false, None)
    }
    pub(super) fn with_options(
        module: &'a ast::Module,
        analyzing: bool,
        limit: Option<usize>,
    ) -> Result<Self, Diagnostic> {
        Self::with_standard(module, analyzing, limit, &Default::default())
    }
    pub(super) fn with_standard(
        module: &'a ast::Module,
        analyzing: bool,
        limit: Option<usize>,
        standard: &crate::standard_intrinsics::Calls,
    ) -> Result<Self, Diagnostic> {
        let mut checker = Self::empty(module, analyzing, limit, standard);
        checker.register_local_types(module)?;
        checker.register_local_signatures(module)?;
        if let Err(error) = checker.register_rules() {
            checker.report(error)?;
        }
        Ok(checker)
    }
    pub(super) fn empty(
        module: &'a ast::Module,
        analyzing: bool,
        limit: Option<usize>,
        standard: &crate::standard_intrinsics::Calls,
    ) -> Self {
        let mut checker = Self {
            source_ordinals: BTreeMap::new(),
            standard_intrinsics: standard.clone(),
            assistance_enabled: analyzing && limit.is_none(),
            assistance_work: std::cell::Cell::new(0),
            contextual_numbers: false,
            analyzing,
            diagnostics: Vec::new(),
            holes: Vec::new(),
            globals: BTreeMap::new(),
            checking_constants: Vec::new(),
            initialization: Vec::new(),
            rules: BTreeMap::new(),
            checked_headers: Default::default(),
            imported_functions: Default::default(),
            imported_headers: Default::default(),
            narrative_type_requests: std::cell::RefCell::new(Vec::new()),
            query_origins: Vec::new(),
            argument_origins: Vec::new(),
            semantic_origins: Default::default(),
            generic_origins: BTreeMap::new(),
            rigid_names: BTreeMap::new(),
            editor_bindings: None,
            editor_calls: None,
            incomplete_reads: 0,
            module: checked_rows::ModuleStorage::Borrowed(module),
            solver: Solver::with_presentation(standard.presentation.clone()),
            signatures: Vec::new(),
            invalid_types: BTreeMap::new(),
            invalid_vocabulary: BTreeMap::new(),
            failed_globals: BTreeMap::new(),
            functions: Vec::new(),
            borrowed_parameters: BTreeMap::new(),
            names: BTreeMap::new(),
            declarations: BTreeMap::new(),
            aliases: BTreeMap::new(),
            constructors: BTreeMap::new(),
            rigid_requirements: BTreeMap::new(),
            requirements: Vec::new(),
            concepts: BTreeMap::new(),
            comparison_safety: Default::default(),
            generic_instances: Vec::new(),
            next_rigid: 0,
            next_binding: 0,
            next_target: 0,
        };
        if let Some(limit) = limit {
            checker.solver.limit_work(limit);
        }
        checker
    }
    pub(super) fn register_local_types(&mut self, module: &ast::Module) -> Result<(), Diagnostic> {
        let checker = self;
        for constant in &module.constants {
            if let ast::Statement::Let { name, span, .. } = constant {
                if checker.globals.contains_key(name)
                    || module.functions.iter().any(|f| f.name == *name)
                {
                    let error = type_diagnostics::duplicate(
                        checker.presentation_context(),
                        name,
                        "constant or function",
                        *span,
                        checker.globals.get(name).map(|b| b.span).or_else(|| {
                            module
                                .functions
                                .iter()
                                .find(|f| f.name == *name)
                                .map(|f| f.span)
                        }),
                        "E_SCOPE",
                        "R066",
                    );
                    checker.report(error.clone())?;
                    checker.failed_globals.insert(name.clone(), error);
                    continue;
                }
                let ty = checker.solver.fresh(*span)?;
                let binding = checker.binding(name, ty, *span);
                checker.globals.insert(name.clone(), binding);
            }
        }
        for record in &module.records {
            if let Err(error) = checker.register_type(
                &record.name,
                record.name_span,
                Declaration::Record(record.clone()),
            ) {
                checker.report(error.clone())?;
                checker.invalid_types.insert(record.name.clone(), error);
            }
        }
        for variant in &module.variants {
            let result = checker.transaction(|c| {
                c.register_type(
                    &variant.name,
                    variant.name_span,
                    Declaration::Variant(variant.clone()),
                )?;
                let mut cases = BTreeMap::new();
                for (i, case) in variant.cases.iter().enumerate() {
                    if let Some(previous) = cases.insert(&case.name, case.span) {
                        return Err(type_diagnostics::duplicate(
                            c.presentation_context(),
                            &case.name,
                            "variant case",
                            case.span,
                            Some(previous),
                            "E_SCOPE",
                            "R013",
                        ));
                    }
                    c.constructors
                        .entry(case.name.clone())
                        .or_default()
                        .push((variant.name.clone(), i));
                    c.constructors.insert(
                        format!("{}.{}", variant.name, case.name),
                        vec![(variant.name.clone(), i)],
                    );
                }
                Ok(())
            });
            if let Err(error) = result {
                checker.report(error.clone())?;
                checker.invalid_types.insert(variant.name.clone(), error);
            }
        }
        for alias in &module.aliases {
            if checker.declarations.contains_key(&alias.name)
                || checker.aliases.contains_key(&alias.name)
                || rava_core::reserved_type_name(&alias.name)
                || builtin_arity(&alias.name).is_some()
            {
                let error = if rava_core::reserved_type_name(&alias.name)
                    || builtin_arity(&alias.name).is_some()
                {
                    type_diagnostics::reserved(&alias.name, "type", alias.name_span, "R013")
                } else {
                    type_diagnostics::duplicate(
                        checker.presentation_context(),
                        &alias.name,
                        "type or alias",
                        alias.name_span,
                        checker
                            .aliases
                            .get(&alias.name)
                            .map(|a| a.name_span)
                            .or_else(|| {
                                checker.declarations.get(&alias.name).map(Declaration::span)
                            }),
                        "E_SCOPE",
                        "R013",
                    )
                };
                checker.report(error.clone())?;
                checker.invalid_types.insert(alias.name.clone(), error);
                continue;
            }
            checker.aliases.insert(alias.name.clone(), alias.clone());
        }
        for (name, cases) in [
            ("ArithmeticIssue", vec!["DivisionByZero"]),
            ("AssessmentIssue", vec!["DifferentSubjects"]),
            ("RangeIssue", vec!["Negative", "ZeroPosition", "OutOfRange"]),
        ] {
            for (i, case) in cases.iter().enumerate() {
                checker
                    .constructors
                    .insert(format!("{name}.{case}"), vec![(name.into(), i)]);
            }
        }
        for owner in [
            "DataNode",
            "SelectorIssue",
            "SelectionIssue",
            "SchemaIssue",
            "JsonIssue",
        ] {
            for (index, (case, _)) in tree::cases(owner)
                .expect("tree cases")
                .into_iter()
                .enumerate()
            {
                checker
                    .constructors
                    .insert(format!("{owner}.{case}"), vec![(owner.into(), index)]);
            }
        }
        for shape in rava_core::resources::SHAPES
            .iter()
            .filter(|s| s.kind == "variant")
        {
            for (index, (case, _)) in shape.fields.iter().enumerate() {
                checker
                    .constructors
                    .entry(format!("{}.{}", shape.name, case))
                    .or_default()
                    .push((shape.name.into(), index));
            }
        }
        Ok(())
    }
    pub(super) fn register_local_signatures(
        &mut self,
        module: &ast::Module,
    ) -> Result<(), Diagnostic> {
        let checker = self;
        for (i, function) in module.functions.iter().enumerate() {
            let signature = checker.transaction(|c| {
                if primitive_name(&function.name) {
                    return Err(type_diagnostics::reserved(
                        &function.name,
                        "function",
                        function.name_span,
                        "R016",
                    ));
                }
                if let Some(previous) = c.names.get(&function.name).copied() {
                    return Err(type_diagnostics::duplicate(
                        c.presentation_context(),
                        &function.name,
                        "function",
                        function.name_span,
                        Some(module.functions[previous].name_span),
                        "E_SCOPE",
                        "R016",
                    ));
                }
                c.signature(function, &BTreeMap::new())
            });
            if let Err(error) = &signature {
                checker.report(error.clone())?;
            }
            if let Some(previous) = checker.names.insert(function.name.clone(), i)
                && let Err(error) = &signature
            {
                checker.signatures[previous] = Err(error.clone());
            }
            checker.signatures.push(signature);
            checker.functions.push(None);
        }
        Ok(())
    }
    pub(super) fn report(&mut self, error: Diagnostic) -> Result<(), Diagnostic> {
        if !self.analyzing {
            return Err(error);
        }
        if !self
            .diagnostics
            .iter()
            .any(|d| d.code == error.code && d.labels == error.labels)
            && self.diagnostics.len() < ast::MAX_DIAGNOSTICS
        {
            self.diagnostics.push(error);
        }
        Ok(())
    }
    pub(super) fn transaction<T>(
        &mut self,
        action: impl FnOnce(&mut Self) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        if self.analyzing
            && let Some(remaining) = self.solver.trial_remaining()
            && let Some(token) = self.module.tokens.first()
        {
            let work = self.solver.clone_work(remaining).saturating_add(
                self.module
                    .tokens
                    .len()
                    .saturating_mul(self.functions.len() + 1),
            );
            self.solver.reserve_trial(work, token.span)?;
        }
        let saved = self.analyzing.then(|| self.clone());
        let result = action(self);
        if result.is_err()
            && let Some(saved) = saved
        {
            let work = self.solver.work();
            let assistance = self.assistance_work.get();
            *self = saved;
            self.solver.retain_work(work);
            self.assistance_work.set(assistance);
        }
        result
    }
    pub(super) fn checked_signature(&self, index: usize) -> Result<&Signature, Diagnostic> {
        self.signatures[index].as_ref().map_err(Clone::clone)
    }
    pub(super) fn callable_is_public(&self, name: &str) -> bool {
        self.standard_intrinsics
            .symbols
            .get(&(rava_source::identity::SymbolKind::Function, name.to_owned()))
            .map_or_else(
                || self.module.public.contains(&format!("value:{name}")),
                |origin| origin.public,
            )
    }
    pub(super) fn callable_location(&self, index: usize) -> Option<Span> {
        self.module
            .functions
            .get(index)
            .map(|f| f.name_span)
            .or_else(|| {
                self.functions
                    .get(index)
                    .and_then(Option::as_ref)
                    .map(|f| f.span)
            })
            .or_else(|| {
                checked_rows::CheckedRowView::new(self)
                    .imported_function(index)
                    .map(|slot| slot.origin().declaration_span)
            })
    }
    pub(super) fn callable_name(&self, index: usize) -> Option<&str> {
        self.module
            .functions
            .get(index)
            .map(|f| f.name.as_str())
            .or_else(|| {
                self.functions
                    .get(index)
                    .and_then(Option::as_ref)
                    .map(|f| f.name.as_str())
            })
            .or_else(|| {
                self.names
                    .iter()
                    .find_map(|(name, &ordinal)| (ordinal == index).then_some(name.as_str()))
            })
    }
    fn register_type(
        &mut self,
        name: &str,
        span: Span,
        declaration: Declaration,
    ) -> Result<(), Diagnostic> {
        if rava_core::reserved_type_name(name)
            || builtin_arity(name).is_some()
            || self.declarations.contains_key(name)
        {
            return Err(
                if rava_core::reserved_type_name(name) || builtin_arity(name).is_some() {
                    type_diagnostics::reserved(name, "type", span, "R013")
                } else {
                    type_diagnostics::duplicate(
                        self.presentation_context(),
                        name,
                        "type",
                        span,
                        self.declarations.get(name).map(Declaration::span),
                        "E_SCOPE",
                        "R013",
                    )
                },
            );
        }
        self.declarations.insert(name.into(), declaration);
        Ok(())
    }
    pub(super) fn generic_environment(
        &mut self,
        parameters: &[ast::TypeParameter],
        parent: &BTreeMap<String, Ty>,
    ) -> Result<(Vec<usize>, BTreeMap<String, Ty>), Diagnostic> {
        let mut names = BTreeMap::new();
        let mut env = parent.clone();
        let mut ids = Vec::new();
        for p in parameters {
            if let Some(previous) = names.insert(p.name.clone(), p.span) {
                return Err(type_diagnostics::duplicate(
                    self.presentation_context(),
                    &p.name,
                    "generic parameter",
                    p.span,
                    Some(previous),
                    "E_SCOPE",
                    "R014",
                ));
            }
            let id = self.next_rigid;
            self.next_rigid += 1;
            self.generic_origins.insert(id, p.span);
            self.rigid_names.insert(id, p.name.as_str().into());
            self.name_origin(&p.name, "type_parameter", p.span, Some(p.span), true)?;
            ids.push(id);
            env.insert(p.name.clone(), self.rigid(id));
        }
        Ok((ids, env))
    }
    pub(super) fn signature(
        &mut self,
        f: &ast::Function,
        parent: &BTreeMap<String, Ty>,
    ) -> Result<Signature, Diagnostic> {
        let (rigids, env) = self.generic_environment(&f.generics, parent)?;
        let mut parameters = Vec::new();
        let mut labels = BTreeMap::new();
        let mut names = BTreeMap::new();
        for p in &f.parameters {
            if let Some(previous) = labels.insert(p.label.clone(), p.span) {
                return Err(type_diagnostics::duplicate(
                    self.presentation_context(),
                    &p.label,
                    "parameter label",
                    p.span,
                    Some(previous),
                    "E_LABEL",
                    "R016",
                ));
            }
            if let Some(previous) = names.insert(p.name.clone(), p.name_span) {
                return Err(type_diagnostics::duplicate(
                    self.presentation_context(),
                    &p.name,
                    "parameter binding",
                    p.name_span,
                    Some(previous),
                    "E_SCOPE",
                    "R017",
                ));
            }
            parameters.push((p.label.clone(), self.resolve_type(&p.ty, &env)?));
            if p.span != p.name_span {
                self.name_origin(&p.label, "argument_label", p.span, Some(p.name_span), false)?;
            }
        }
        let result = self.resolve_type(&f.result, &env)?;
        let effects = effects(self, &f.effects, &f.effect_spans, f.span)?;
        let mut constraints = Vec::new();
        let mut seen = BTreeMap::new();
        for c in &f.constraints {
            if let Some(previous) = seen.insert(c.name.clone(), c.span) {
                return Err(type_diagnostics::duplicate(
                    self.presentation_context(),
                    &c.name,
                    "generic constraint",
                    c.span,
                    Some(previous),
                    "E_TYPE",
                    "R014",
                ));
            }
            let Some(Ty::Rigid { id, .. }) = env.get(&c.name) else {
                return Err(type_diagnostics::generic_constraint(
                    &c.name,
                    &f.generics,
                    c.span,
                ));
            };
            if !rigids.contains(id) {
                return Err(type_diagnostics::generic_constraint(
                    &c.name,
                    &f.generics,
                    c.span,
                ));
            }
            let requirement = if c.order {
                Requirement::Order
            } else {
                Requirement::Equality
            };
            self.rigid_requirements.insert(*id, requirement);
            self.name_origin(
                &c.name,
                "type_parameter",
                c.span,
                self.generic_origins.get(id).copied(),
                false,
            )?;
            constraints.push((self.rigid(*id), requirement));
        }
        Ok(Signature {
            origins: std::sync::Arc::new(SignatureOrigins {
                name: f.name.clone(),
                parameters: f
                    .parameters
                    .iter()
                    .map(|p| (p.label.clone(), p.ty_span))
                    .collect(),
                result: Some(f.result_span),
                constraints: f.constraints.iter().map(|c| c.span).collect(),
                effects: f.effects_span.or(Some(f.result_span)),
                defaults: f
                    .parameters
                    .iter()
                    .filter_map(|p| {
                        p.default
                            .as_ref()
                            .map(|value| (p.label.clone(), value.clone()))
                    })
                    .collect(),
            }),
            parameters,
            result,
            effects,
            rigids,
            generic_names: f.generics.iter().map(|g| g.name.clone()).collect(),
            constraints,
        })
    }
    pub(super) fn rigid(&self, id: usize) -> Ty {
        Ty::rigid(id, self.rigid_names[&id].clone())
    }
    pub(super) fn binding(&mut self, name: &str, ty: Ty, span: Span) -> Binding {
        let id = self.next_binding;
        self.next_binding += 1;
        let binding = Binding {
            id,
            name: name.into(),
            ty,
            span,
            parameter: None,
            incomplete: false,
        };
        if let Some(bindings) = &mut self.editor_bindings
            && bindings.len() < rava_core::MAX_SEMANTIC_FACTS
        {
            let mut visible = binding.clone();
            if let Ok(ty) = self.solver.resolve_checked(&binding.ty, span) {
                visible.ty = ty;
            }
            bindings.push(visible);
        }
        binding
    }
    fn target(&mut self) -> usize {
        let id = self.next_target;
        self.next_target += 1;
        id
    }
    pub(super) fn check_declarations(&mut self) -> Result<(), Diagnostic> {
        for alias in self.module.aliases.clone() {
            if self.invalid_types.contains_key(&alias.name) {
                continue;
            }
            let checked = self.transaction(|c| {
                c.resolve_type(
                    &ast::Type::Named(Box::new(ast::NamedType {
                        name: alias.name.clone(),
                        span: alias.name_span,
                    })),
                    &BTreeMap::new(),
                )
            });
            match checked {
                Ok(ty) => {
                    self.checked_headers.aliases.insert(alias.name, ty);
                }
                Err(error) => {
                    self.report(error.clone())?;
                    self.invalid_types.insert(alias.name, error);
                }
            }
        }
        for declaration in self.declarations.values().cloned().collect::<Vec<_>>() {
            let name = match &declaration {
                Declaration::Record(r) => r.name.clone(),
                Declaration::Variant(v) => v.name.clone(),
            };
            if self.invalid_types.contains_key(&name) {
                continue;
            }
            let checked = self.transaction(|c| {
                let (_, env) = c.generic_environment(declaration.generics(), &BTreeMap::new())?;
                match declaration {
                    Declaration::Record(r) => {
                        let mut fields = BTreeMap::new();
                        for f in r.fields {
                            if let Some(previous) = fields.insert(f.name.clone(), f.span) {
                                return Err(type_diagnostics::duplicate(
                                    c.presentation_context(),
                                    &f.name,
                                    "record field",
                                    f.span,
                                    Some(previous),
                                    "E_TYPE",
                                    "R013",
                                ));
                            }
                            c.resolve_type(&f.ty, &env)?;
                        }
                    }
                    Declaration::Variant(v) => {
                        for case in v.cases {
                            if let Some(t) = case.payload {
                                c.resolve_type(&t, &env)?;
                            }
                        }
                    }
                }
                Ok(())
            });
            if let Err(error) = checked {
                self.report(error.clone())?;
                self.invalid_types.insert(name, error);
            }
        }
        self.propagate_invalid_types();
        Ok(())
    }
    pub(super) fn check_all(&mut self) -> Result<(), Diagnostic> {
        self.check_source_bodies()?;
        if !self.diagnostics.is_empty() || !self.holes.is_empty() {
            return Ok(());
        }
        ownership::check_all(self)?;
        task_ownership::check_all(self)?;
        self.fingerprint_rules()?;
        Ok(())
    }
    pub(super) fn check_source_bodies(&mut self) -> Result<(), Diagnostic> {
        self.check_declarations()?;
        self.prepare_concepts()?;
        for binding in self.globals.values().cloned().collect::<Vec<_>>() {
            if self.failed_globals.contains_key(&binding.name) {
                continue;
            }
            if let Err(error) = self.transaction(|c| c.infer_global(&binding, binding.span)) {
                self.report(error.clone())?;
                self.failed_globals.insert(binding.name, error);
            }
        }
        if let Err(error) = self.check_rules() {
            self.report(error)?;
        }
        for index in 0..self.module.functions.len() {
            if self.analyzing {
                let checkpoint = self.clone();
                if let Err(error) = self.check_function(index) {
                    let work = self.solver.work();
                    let holes = self.hole_diagnostics(checkpoint.holes.len());
                    let assistance = self.assistance_work.get();
                    let prior_count = checkpoint.editor_bindings.as_ref().map_or(0, Vec::len);
                    let retained: Vec<_> = self
                        .editor_bindings
                        .as_ref()
                        .into_iter()
                        .flatten()
                        .skip(prior_count)
                        .filter_map(|binding| {
                            let mut retained = binding.clone();
                            let ty = self
                                .solver
                                .resolve_checked(&binding.ty, binding.span)
                                .ok()?;
                            if !partial::resolved(&ty) {
                                return None;
                            }
                            retained.incomplete |= !partial::resolved(&binding.ty);
                            retained.ty = ty;
                            Some(retained)
                        })
                        .collect();
                    *self = checkpoint;
                    if let Some(bindings) = &mut self.editor_bindings {
                        bindings.extend(
                            retained
                                .into_iter()
                                .take(rava_core::MAX_SEMANTIC_FACTS.saturating_sub(bindings.len())),
                        );
                    }
                    self.assistance_work.set(assistance);
                    self.solver.retain_work(work);
                    self.diagnostics.extend(holes);
                    self.report(error)?;
                    if self.diagnostics.len() >= ast::MAX_DIAGNOSTICS {
                        break;
                    }
                }
            } else {
                self.check_function(index)?;
            }
        }
        if !self.diagnostics.is_empty() || !self.holes.is_empty() {
            return self.check_partial_bodies();
        }
        for (ty, span) in self.narrative_type_requests.borrow().clone() {
            if let Ty::Named(name, args) = &ty {
                if let Some(name) = name.strip_prefix("$Validated:") {
                    let (subject, _) = self.rule_subject(name).ok_or_else(|| {
                        self.name_problem(
                            Reason::UnknownRule,
                            "E_VOCABULARY",
                            name,
                            span,
                            self.rules.iter().map(|(name, info)| {
                                resolution_diagnostics::Candidate::value(
                                    name,
                                    Some(&info.subject),
                                    Some(info.declaration.name_span),
                                )
                            }),
                        )
                    })?;
                    let subject = subject.clone();
                    self.solver.unify(&subject, &args[0], span)?;
                } else {
                    self.requirements.push(TypeRequirement {
                        ty: args[0].clone(),
                        requirement: Requirement::Equality,
                        span,
                        operation: name.clone(),
                        origin: Some(span),
                        context: None,
                    });
                }
            }
        }
        self.initialize_constants()?;
        self.check_requirements()?;
        for f in self.functions.iter().flatten() {
            self.check_determined_stmts(&f.body)?;
            obligations::check(self, f)?;
        }
        Ok(())
    }
    // Infer a constant before its type is inspected by a caller or projection.
    // The same binding variable is retained at every use, including forward uses.
    fn infer_global(&mut self, binding: &Binding, at: Span) -> Result<(), Diagnostic> {
        if let Some(error) = self.failed_globals.get(&binding.name) {
            return Err(error.clone());
        }
        if let Some(constant) = self.imported_headers.constant(&binding.name) {
            self.solver.unify(&constant.ty, &binding.ty, at)?;
            return Ok(());
        }
        if self
            .globals
            .get(&binding.name)
            .is_some_and(|b| b.id == binding.id)
        {
            let index = self.names[&format!("$init:{}", binding.name)];
            if self.functions[index].is_none() {
                if let Some(start) = self
                    .checking_constants
                    .iter()
                    .position(|(i, _)| *i == index)
                {
                    let names = self.checking_constants[start..]
                        .iter()
                        .map(|(i, _)| self.module.functions[*i].name.as_str())
                        .chain(std::iter::once(binding.name.as_str()));
                    let p = presentation::Presentation::prepare_iter(
                        self.presentation_context(),
                        at,
                        std::iter::empty(),
                        names.clone(),
                    )?;
                    let mut nodes = p.vector(names.clone().count())?;
                    for name in names {
                        let name = if self.solver.presentation.is_some() {
                            p.name(name)?
                        } else {
                            name.trim_start_matches("$init:").to_owned()
                        };
                        nodes.push(name);
                    }
                    let origins = self.checking_constants[start..]
                        .iter()
                        .map(|(_, at)| *at)
                        .collect::<Vec<_>>();
                    return Err(constants::cycle(nodes, &origins, at));
                }
                self.checking_constants.push((index, at));
                let before = self.incomplete_reads;
                let checked = self.check_function(index);
                self.checking_constants.pop();
                checked?;
                if self.incomplete_reads > before
                    && let Some(global) = self.globals.get_mut(&binding.name)
                {
                    global.incomplete = true;
                }
            }
        }
        Ok(())
    }
    pub(super) fn check_function(&mut self, index: usize) -> Result<(), Diagnostic> {
        if self.functions[index].is_some() {
            return Ok(());
        }
        let function = &self.module.checking()?.functions[index];
        let sig = self.checked_signature(index)?.clone();
        for (_, ty) in &sig.parameters {
            self.valid_type_dependency(ty)?;
        }
        self.valid_type_dependency(&sig.result)?;
        let env = sig
            .generic_names
            .iter()
            .zip(&sig.rigids)
            .map(|(n, id)| (n.clone(), self.rigid(*id)))
            .collect();
        let mut ctx = Context {
            source_origin: self.callable_origin(
                &function.name,
                rava_source::identity::SymbolKind::Function,
                &sig.rigids,
                function.span,
            )?,
            depth: 1,
            binding_depths: BTreeMap::new(),
            producing: None,
            return_expectation: Some(diagnostics::Expectation {
                ty: sig.result.clone(),
                reason: diagnostics::ExpectationReason::Return(function.name.clone()),
                origin: sig.origins.result,
            }),
            bindings: self.globals.clone(),
            locals: BTreeSet::new(),
            used: BTreeSet::new(),
            generic_names: env,
            rigids: sig.rigids.clone(),
            result: sig.result.clone(),
            effects: sig.effects,
            in_guard: false,
            effects_origin: sig.origins.effects,
            pure_context: None,
            yield_target: None,
            control_origins: BTreeMap::new(),
            repeats: Vec::new(),
            fors: Vec::new(),
        };
        for (label, value) in &sig.origins.defaults {
            let ty = sig
                .parameters
                .iter()
                .find(|(name, _)| name == label)
                .unwrap()
                .1
                .clone();
            self.expr_expected(
                value,
                &mut ctx,
                diagnostics::Expectation {
                    ty,
                    reason: diagnostics::ExpectationReason::Default {
                        function: function.name.clone(),
                        label: label.clone(),
                    },
                    origin: sig.origins.parameters.get(label).copied(),
                },
            )?;
        }
        let params = self.bind_parameters(function, &sig, &mut ctx);
        let (body, exits) = self.statements(&function.statements, &mut ctx)?;
        if exits.contains(&Exit::Local) {
            return Err(control_diagnostics::completion(
                self.presentation_context(),
                &function.name,
                &self.solver.resolve_checked(&sig.result, function.span)?,
                function.span,
                Some(function.result_span),
                control_diagnostics::Completion::Function,
            ));
        }
        self.functions[index] = Some(Function {
            source_origin: ctx.source_origin,
            name: function.name.clone(),
            span: function.span,
            signature: sig,
            parameters: params,
            captures: Vec::new(),
            body,
            lambda: false,
        });
        Ok(())
    }
    pub(super) fn bind_parameters(
        &mut self,
        f: &ast::Function,
        sig: &Signature,
        ctx: &mut Context,
    ) -> Vec<Parameter> {
        let mut params = Vec::new();
        for (p, (_, ty)) in f.parameters.iter().zip(&sig.parameters) {
            let mut binding = self.binding(&p.name, ty.clone(), p.name_span);
            binding.parameter = Some(std::sync::Arc::new((f.name.clone(), p.label.clone())));
            ctx.locals.insert(p.name.clone());
            ctx.insert_binding(p.name.clone(), binding.clone());
            params.push(Parameter {
                label: p.label.clone(),
                binding,
            });
        }
        if params.len() == 1 {
            ctx.insert_binding("it".into(), params[0].binding.clone());
        }
        params
    }
    pub(super) fn instantiate_signature(
        &mut self,
        index: usize,
        span: Span,
    ) -> Result<(Signature, Vec<Ty>), Diagnostic> {
        self.reserve_editor_signature(index, span)?;
        let original = self.checked_signature(index)?.clone();
        let mut arguments = Vec::new();
        for _ in &original.rigids {
            arguments.push(self.solver.fresh(span)?);
        }
        let map = original
            .rigids
            .iter()
            .copied()
            .zip(arguments.clone())
            .collect();
        let sig = Signature {
            origins: original.origins.clone(),
            parameters: original
                .parameters
                .iter()
                .map(|(n, t)| self.solver.expand(t, &map, span).map(|ty| (n.clone(), ty)))
                .collect::<Result<Vec<_>, _>>()?,
            result: self.solver.expand(&original.result, &map, span)?,
            effects: original.effects,
            rigids: Vec::new(),
            generic_names: Vec::new(),
            constraints: original
                .constraints
                .iter()
                .map(|(t, r)| self.solver.expand(t, &map, span).map(|ty| (ty, *r)))
                .collect::<Result<Vec<_>, _>>()?,
        };
        for (i, (ty, r)) in sig.constraints.iter().enumerate() {
            self.require_for(
                ty.clone(),
                *r,
                span,
                &original.origins.name,
                original.origins.constraints.get(i).copied(),
            );
        }
        if !original.rigids.is_empty() {
            self.generic_instances
                .push((index, arguments.clone(), span));
        }
        Ok((sig, arguments))
    }
    pub(super) fn callable(
        &mut self,
        name: &str,
        span: Span,
        ctx: &mut Context,
    ) -> Result<(Target, Signature), Diagnostic> {
        self.reserve_editor_callable(name, ctx, span)?;
        if let Some(primitive) = name.strip_prefix("Core.") {
            if crate::catalog::primitive(primitive).is_none() {
                return Err(self.unknown_function(name, span, ctx));
            }
            let mut sig = self.primitive_signature(primitive, span)?;
            std::sync::Arc::make_mut(&mut sig.origins).name = name.into();
            return Ok((Target::Primitive(primitive.into(), sig.clone()), sig));
        }
        if let Some(binding) = ctx.bindings.get(name) {
            self.reserve_editor_callable_binding(binding, span)?;
            let binding = binding.clone();
            self.infer_global(&binding, span)?;
            ctx.used.insert(binding.id);
            let ty = self.solver.resolve_checked(&binding.ty, span)?;
            let Ty::Function(parameters, result, effects) = ty else {
                let p = self.presentation(span, &[&ty], &[name])?;
                let name = p.name(name)?;
                let mut explanation = Explanation::new(Reason::NotCallable);
                explanation.fact(
                    FactValue::Name {
                        spelling: p.text(format_args!("{name}"))?,
                        namespace: "binding".into(),
                    },
                    Some(binding.span),
                );
                explanation.fact(
                    FactValue::ActualType(self.display_type(&ty, span)?),
                    Some(span),
                );
                return Err(issue(
                    "E_TYPE",
                    "R016",
                    format!(
                        "`{name}` is {}, so it cannot be called as a function.",
                        self.display_type(&ty, span)?
                    ),
                    span,
                )
                .explained(explanation));
            };
            let sig = Signature {
                origins: std::sync::Arc::new(SignatureOrigins {
                    name: name.into(),
                    ..Default::default()
                }),
                parameters,
                result: *result,
                effects,
                rigids: Vec::new(),
                generic_names: Vec::new(),
                constraints: Vec::new(),
            };
            let value = Expr {
                ty: binding.ty.clone(),
                kind: Kind::Binding(binding),
                span,
                exits: local(),
            };
            return Ok((Target::Local(Box::new(value)), sig));
        }
        if primitive_name(name) {
            let mut sig = self.primitive_signature(name, span)?;
            std::sync::Arc::make_mut(&mut sig.origins).name = name.into();
            return Ok((Target::Primitive(name.into(), sig.clone()), sig));
        }
        if let Some(intrinsic) = self.standard_intrinsics.http_serving_intrinsic(name) {
            let signature = self.standard_signature(&intrinsic, span)?;
            return Ok((Target::Standard(intrinsic, signature.clone()), signature));
        }
        let index = self
            .names
            .get(name)
            .copied()
            .ok_or_else(|| self.unknown_function(name, span, ctx))?;
        let (sig, args) = self.instantiate_signature(index, span)?;
        Ok((Target::Named(index, args), sig))
    }
    pub(super) fn coerce(&mut self, mut value: Expr, expected: &Ty) -> Result<Expr, Diagnostic> {
        let actual = self.solver.resolve_checked(&value.ty, value.span)?;
        let target = self.solver.resolve_checked(expected, value.span)?;
        if target == Ty::named("Nat", vec![])
            && actual == Ty::Int
            && matches!(value.kind, Kind::Literal(ast::ExprKind::Integer(_)))
        {
            return Ok(self.internal_call(
                "_nat_literal",
                vec![("value".into(), value)],
                target,
                0,
            ));
        }
        if target == Ty::Number
            && actual == Ty::Int
            && let Some(number) = exact_number(&value)
        {
            self.contextual_numbers = true;
            return Ok(number);
        }
        if self.solver.coerce_types(&actual, &target, value.span)? {
            return Ok(Expr {
                ty: target,
                span: value.span,
                exits: value.exits.clone(),
                kind: Kind::Coerce(Box::new(value)),
            });
        }
        value.ty = self.solver.resolve_checked(&value.ty, value.span)?;
        Ok(value)
    }
    fn arguments(
        &mut self,
        args: &[ast::Argument],
        sig: &Signature,
        ctx: &mut Context,
        span: Span,
    ) -> Result<CheckedArguments, Diagnostic> {
        let mut seen = BTreeSet::new();
        let mut result = Vec::new();
        let mut flow = local();
        for a in args {
            let expected = sig
                .parameters
                .iter()
                .find(|(label, _)| label == &a.label)
                .ok_or_else(|| {
                    self.argument_problem(Reason::UnknownArgument, &a.label, a.span, args, sig)
                })?
                .1
                .clone();
            if !seen.insert(a.label.clone()) {
                return Err(self.argument_problem(
                    Reason::DuplicateArgument,
                    &a.label,
                    a.span,
                    args,
                    sig,
                ));
            }
            let value = self.expr_expected(
                &a.value,
                ctx,
                diagnostics::Expectation {
                    ty: expected,
                    reason: diagnostics::ExpectationReason::Argument {
                        function: sig.origins.name.clone(),
                        label: a.label.clone(),
                    },
                    origin: sig.origins.parameters.get(&a.label).copied(),
                },
            )?;
            flow = sequence(&flow, &value.exits);
            result.push((a.label.clone(), value));
        }
        for (label, ty) in &sig.parameters {
            if !seen.contains(label)
                && let Some(default) = sig.origins.defaults.get(label)
            {
                let value = self.expr_expected(
                    default,
                    ctx,
                    diagnostics::Expectation {
                        ty: ty.clone(),
                        reason: diagnostics::ExpectationReason::Default {
                            function: sig.origins.name.clone(),
                            label: label.clone(),
                        },
                        origin: sig.origins.parameters.get(label).copied(),
                    },
                )?;
                seen.insert(label.clone());
                result.push((label.clone(), value));
            }
        }
        if let Some((name, _)) = sig
            .parameters
            .iter()
            .find(|(label, _)| !seen.contains(label))
        {
            return Err(self.argument_problem(Reason::MissingArguments, name, span, args, sig));
        }
        Ok((result, flow))
    }
    fn pattern_binding(
        &mut self,
        pair: &(String, Span),
        ty: Ty,
        ctx: &mut Context,
    ) -> Result<Binding, Diagnostic> {
        if !ctx.locals.insert(pair.0.clone()) {
            return Err(type_diagnostics::duplicate(
                self.presentation_context(),
                &pair.0,
                "pattern binding",
                pair.1,
                ctx.bindings.get(&pair.0).map(|b| b.span),
                "E_SCOPE",
                "R017",
            ));
        }
        let binding = self.binding(&pair.0, ty, pair.1);
        ctx.insert_binding(pair.0.clone(), binding.clone());
        Ok(binding)
    }
    fn pattern(
        &mut self,
        pattern: &ast::Pattern,
        subject: &Ty,
        ctx: &mut Context,
    ) -> Result<(Pattern, Option<String>), Diagnostic> {
        Ok(match &pattern.kind {
            ast::PatternKind::Anything => (Pattern::Any(pattern.span), None),
            ast::PatternKind::Constructor(constructor) => {
                // `? otherwise`: its first arm keeps the value of a perfect
                // Outcome or a present Option.
                let name = if constructor.name == ast::REPLACED_SUCCESS {
                    match self
                        .solver
                        .resolve_checked(subject, constructor.name_span)?
                    {
                        Ty::Named(name, _) if name == "Option" => "present",
                        Ty::Named(name, _) if name == "Outcome" => "perfect",
                        Ty::Var(_) => "perfect",
                        other => {
                            return Err(control_diagnostics::replacement_subject(
                                self.presentation_context(),
                                &other,
                                constructor.name_span,
                            ));
                        }
                    }
                } else {
                    constructor.name.as_str()
                };
                let (ty, case) = self.constructor(name, constructor.name_span)?;
                self.constructor_origin(&ty, case, constructor.name_span)?;
                self.solver.unify(subject, &ty, constructor.name_span)?;
                let payload_type = self.cases(&ty, constructor.name_span)?[case].1.clone();
                let payload = match (&constructor.payload, payload_type.clone()) {
                    (Some(payload), Some(ty)) => {
                        Some(Box::new(self.nested_pattern(payload, &ty, ctx)?))
                    }
                    (None, None) => None,
                    _ => {
                        return Err(type_diagnostics::pattern_payload(
                            self.presentation_context(),
                            name,
                            &ty,
                            payload_type.as_ref(),
                            constructor.payload.is_some(),
                            pattern.span,
                        ));
                    }
                };
                (
                    Pattern::Case {
                        case,
                        payload,
                        span: constructor.name_span,
                    },
                    Some(format!("case:{case}")),
                )
            }
            ast::PatternKind::Empty => {
                let element = self.solver.fresh(pattern.span)?;
                self.solver
                    .unify(subject, &Ty::list(element), pattern.span)?;
                (
                    Pattern::Case {
                        case: 0,
                        payload: None,
                        span: pattern.span,
                    },
                    Some("case:0".into()),
                )
            }
            ast::PatternKind::Cons { head, tail } => {
                let element = self.solver.fresh(pattern.span)?;
                let list = Ty::list(element.clone());
                self.solver.unify(subject, &list, pattern.span)?;
                let head = self.pattern_binding(head, element, ctx)?;
                let tail = self.pattern_binding(tail, list, ctx)?;
                (
                    Pattern::Cons {
                        head,
                        tail,
                        span: pattern.span,
                    },
                    Some("case:1".into()),
                )
            }
            ast::PatternKind::Pair { left, right } => {
                let a = self.solver.fresh(left.span)?;
                let b = self.solver.fresh(right.span)?;
                self.solver
                    .unify(subject, &Ty::pair(a.clone(), b.clone()), pattern.span)?;
                let left = self.nested_pattern(left, &a, ctx)?;
                let right = self.nested_pattern(right, &b, ctx)?;
                (
                    Pattern::Pair {
                        left: Box::new(left),
                        right: Box::new(right),
                        span: pattern.span,
                    },
                    None,
                )
            }
            ast::PatternKind::Name(name) => (
                Pattern::Bind(self.pattern_binding(
                    &(name.clone(), pattern.span),
                    subject.clone(),
                    ctx,
                )?),
                None,
            ),
            ast::PatternKind::Fields(fields) => {
                if narrative::private_carrier(&self.solver.resolve_checked(subject, pattern.span)?)
                {
                    return Err(type_diagnostics::private_carrier(
                        self.presentation_context(),
                        &self.solver.resolve_checked(subject, pattern.span)?,
                        fields.first().map_or("field pattern", |f| f.field.as_str()),
                        pattern.span,
                    ));
                }
                let available = self.source_fields(subject, pattern.span)?;
                let mut seen = BTreeSet::new();
                let mut result = Vec::new();
                for field in fields {
                    self.source_field_access(subject, &field.field, field.field_span)?;
                    self.field_origin(subject, &field.field, field.field_span)?;
                    if !seen.insert(field.field.clone()) {
                        return Err({
                            let mut d = self.field_problem(
                                Reason::DuplicateField,
                                subject,
                                &field.field,
                                field.field_span,
                                &available,
                                &fields.iter().map(|f| f.field.clone()).collect::<Vec<_>>(),
                            );
                            d.rule = Some("R023");
                            if let Some(first) = fields.iter().find(|f| f.field == field.field) {
                                d.labels.push(rava_source::Label {
                                    span: first.field_span,
                                    primary: false,
                                    message: "This field was already selected here.".into(),
                                });
                            }
                            d
                        });
                    }
                    let ty = available
                        .iter()
                        .find(|(name, _, _)| name == &field.field)
                        .ok_or_else(|| {
                            self.field_problem(
                                Reason::UnknownField,
                                subject,
                                &field.field,
                                field.field_span,
                                &available,
                                &fields.iter().map(|f| f.field.clone()).collect::<Vec<_>>(),
                            )
                        })?
                        .1
                        .clone();
                    let binding =
                        self.pattern_binding(&(field.local.clone(), field.local_span), ty, ctx)?;
                    result.push((field.field.clone(), binding));
                }
                (Pattern::Fields(result, pattern.span), None)
            }
            ast::PatternKind::Literal(value) => {
                let checked = self.expr(value, ctx, Some(subject.clone()))?;
                let value = match self.solver.resolve_checked(&checked.ty, value.span)? {
                    Ty::Number => number_literal_syntax(value).unwrap_or_else(|| value.clone()),
                    _ => value.clone(),
                };
                let key = literal_pattern_key(&value)?;
                (Pattern::Literal(value), Some(key))
            }
        })
    }
    /// The pattern at a payload or pair position (Design 117). Every name it
    /// binds belongs to the arm, so a name bound twice is refused.
    fn nested_pattern(
        &mut self,
        pattern: &ast::Pattern,
        subject: &Ty,
        ctx: &mut Context,
    ) -> Result<Pattern, Diagnostic> {
        Ok(self.pattern(pattern, subject, ctx)?.0)
    }
    fn coverage(
        &self,
        subject: &Ty,
        covered: &BTreeSet<String>,
        span: Span,
    ) -> Result<diagnostics::Coverage, Diagnostic> {
        let ty = self.solver.resolve_checked(subject, span)?;
        let alternatives = match &ty {
            Ty::Bool => Some(vec![
                ("bool:true".into(), "true".into(), None),
                ("bool:false".into(), "false".into(), None),
            ]),
            Ty::Unit => Some(vec![("unit".into(), "()".into(), None)]),
            Ty::Named(..) => self.source_cases(&ty, span).ok().map(|cases| {
                cases
                    .into_iter()
                    .enumerate()
                    .map(|(i, (name, payload))| (format!("case:{i}"), name, payload))
                    .collect()
            }),
            _ => None,
        };
        Ok(diagnostics::Coverage {
            ty,
            alternatives,
            covered: covered.clone(),
            witness: None,
        })
    }
}
fn integer_pattern(raw: &str) -> num_bigint::BigInt {
    let digits = raw.replace('_', "");
    let (value, radix) = digits
        .strip_prefix("0x")
        .map_or((digits.as_str(), 10), |v| (v, 16));
    num_bigint::BigInt::parse_bytes(value.as_bytes(), radix).expect("validated integer pattern")
}

/// A whole-number literal (or its negation) where a Number is expected is that exact
/// Number, written as the decimal literal that means the same value.
fn exact_number(value: &Expr) -> Option<Expr> {
    let kind = match &value.kind {
        Kind::Literal(ast::ExprKind::Integer(raw)) => {
            Kind::Literal(ast::ExprKind::Number(format!("{}.0", integer_pattern(raw))))
        }
        Kind::Unary(ast::Unary::Negate, inner) => {
            Kind::Unary(ast::Unary::Negate, Box::new(exact_number(inner)?))
        }
        _ => return None,
    };
    Some(Expr {
        kind,
        ty: Ty::Number,
        span: value.span,
        exits: value.exits.clone(),
    })
}
/// The same conversion for a literal pattern's syntax.
fn number_literal_syntax(value: &ast::Expr) -> Option<ast::Expr> {
    let kind = match &value.kind {
        ast::ExprKind::Integer(raw) => ast::ExprKind::Number(format!("{}.0", integer_pattern(raw))),
        ast::ExprKind::Unary(ast::Unary::Negate, inner) => {
            ast::ExprKind::Unary(ast::Unary::Negate, Box::new(number_literal_syntax(inner)?))
        }
        _ => return None,
    };
    Some(ast::Expr::new(kind, value.span))
}

/// One literal identity for exhaustiveness and outcome-flow partitions.
pub(super) fn literal_pattern_key(value: &ast::Expr) -> Result<String, Diagnostic> {
    Ok(match &value.kind {
        ast::ExprKind::Bool(b) => format!("bool:{b}"),
        ast::ExprKind::Unit => "unit".into(),
        ast::ExprKind::String(s) => format!("string:{s:?}"),
        ast::ExprKind::Integer(raw) => format!("int:{}", integer_pattern(raw)),
        ast::ExprKind::Number(raw) => {
            let (n, d) = super::super::decimal_parts(raw, value.span)?;
            let n = num_bigint::BigInt::parse_bytes(n.as_bytes(), 10)
                .expect("validated numeric pattern");
            let d = num_bigint::BigInt::parse_bytes(d.as_bytes(), 10)
                .expect("validated numeric pattern");
            format!("number:{}", num_rational::BigRational::new(n, d))
        }
        ast::ExprKind::Unary(ast::Unary::Negate, inner) => match &inner.kind {
            ast::ExprKind::Integer(raw) => format!("int:{}", -integer_pattern(raw)),
            ast::ExprKind::Number(_) => {
                let positive = literal_pattern_key(inner)?;
                let digits = positive.strip_prefix("number:").unwrap_or(&positive);
                format!("number:-{digits}")
            }
            _ => {
                return Err(crate::failures::internal(
                    crate::failures::Check::UnexpectedNegativePattern,
                    "R023",
                    value.span,
                ));
            }
        },
        _ => {
            return Err(crate::failures::internal(
                crate::failures::Check::UnexpectedLiteralPattern,
                "R023",
                value.span,
            ));
        }
    })
}
