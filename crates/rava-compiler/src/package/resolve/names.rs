//! Source namespaces and scope-aware rewriting over original syntax.
use super::super::*;
use rava_source::identity::SymbolKind;
mod checked;
mod index;
mod work;
pub(super) use index::NamespaceIndex;

#[derive(Clone, Default)]
pub(super) struct Symbols {
    checked: Option<Vec<checked::Name>>,
    types: BTreeSet<String>,
    values: BTreeSet<String>,
    rules: BTreeSet<String>,
    cases: BTreeMap<String, Vec<String>>,
    public: BTreeSet<String>,
    kinds: BTreeMap<(String, String), SymbolKind>,
    origins: BTreeMap<(String, String), Span>,
}
pub(super) struct Resolver<'a> {
    pub(super) unqualified_root: bool,
    pub(super) namespace_diagnostics: Option<&'a dyn Fn(usize) -> Result<(), Diagnostic>>,
    pub(super) namespace_work: Option<&'a dyn Fn(usize) -> Result<(), Diagnostic>>,
    pub(super) origin: &'a ModuleOrigin,
    pub(super) standard_calls: &'a std::cell::RefCell<crate::standard_intrinsics::Calls>,
    pub(super) domain: &'a str,
    pub(super) owner: &'a ModuleIdentity,
    pub(super) linked_symbols: Option<&'a local::LinkedSymbols>,
    pub(super) source: &'a SourceSnapshot,
    pub(super) symbols: &'a BTreeMap<ModuleIdentity, Symbols>,
    pub(super) namespace_index: Option<&'a NamespaceIndex<'a>>,
    pub(super) own_namespace: Option<&'a Symbols>,
    pub(super) aliases: BTreeMap<String, ModuleIdentity>,
    pub(super) alias_origins: BTreeMap<String, Span>,
    /// The bridge bindings native declarations reserve in this module.
    pub(super) adapter_bridges:
        Option<&'a BTreeMap<String, crate::standard_intrinsics::AdapterBridge>>,
}
impl Resolver<'_> {
    /// Whether this module declares a value with this exact name.
    pub(super) fn declares_value(&self, name: &str) -> Result<bool, Diagnostic> {
        let own = self.own_namespace()?;
        self.contains_symbol(own, "value", name)
    }
    fn bridge(
        &self,
        locals: &BTreeSet<String>,
        name: &str,
    ) -> Result<Option<&crate::standard_intrinsics::AdapterBridge>, Diagnostic> {
        match self.adapter_bridges {
            Some(bridges) if !self.contains(locals, name)? => Ok(bridges.get(name)),
            _ => Ok(None),
        }
    }
    pub(super) fn qualify_kind(&self, name: &str, kind: SymbolKind) -> Result<String, Diagnostic> {
        if let Some(linked) = self.linked_symbols {
            self.receiving_name(linked, self.owner, kind, name)
        } else if self.unqualified_root {
            Ok(name.into())
        } else {
            Ok(format!("{}.{name}", self.domain))
        }
    }
    pub(super) fn qualify(&self, name: &str, category: &str) -> Result<String, Diagnostic> {
        let own = self.own_namespace()?;
        let kind = self
            .symbol_kind(own, category, name)?
            .expect("declared namespace member");
        self.qualify_kind(name, kind)
    }
    fn imported_name(
        &self,
        owner: &ModuleIdentity,
        name: &str,
        category: &str,
    ) -> Result<String, Diagnostic> {
        if let Some(linked) = self.linked_symbols {
            let target = self.namespace(owner)?;
            let kind = self
                .symbol_kind(target, category, name)?
                .expect("checked imported namespace member");
            self.receiving_name(linked, owner, kind, name)
        } else {
            Ok(format!(
                "{}.{name}",
                owner.domain().expect("package module domain")
            ))
        }
    }

    fn component_span(&self, whole: &str, span: Span, start: usize, length: usize) -> Option<Span> {
        let raw = self.source.slice(span).ok()?;
        if raw != whole
            && !raw
                .strip_prefix(whole)
                .is_some_and(|rest| rest.starts_with('.'))
        {
            return None;
        }
        self.source
            .span(span.range().start + start..span.range().start + start + length)
            .ok()
    }
    pub(super) fn generic_alias(&self, name: &str, span: Span) -> Diagnostic {
        let mut error = d::alias(
            name,
            span,
            self.alias_origins.get(name).copied(),
            "A type parameter cannot shadow an import alias. Rename the parameter or the alias.",
        );
        error.rule = Some("R017");
        for fact in &mut error.explanation.as_mut().unwrap().facts {
            if let FactValue::Requirement { rule, .. } = &mut fact.value {
                *rule = "R017".into();
            }
        }
        error
    }
    pub(super) fn resolve(
        &self,
        name: &str,
        category: &str,
        span: rava_source::Span,
    ) -> Result<String, Diagnostic> {
        self.admit(name.len() + 1)?;
        let own = self.own_namespace()?;
        let contains =
            |symbols: &Symbols, name: &str| self.contains_symbol(symbols, category, name);
        if let Some((alias, rest)) = name.split_once('.') {
            if alias == "Core" {
                self.admit(
                    (crate::catalog::BUILTIN_TYPE_NAMES.len()
                        + rava_core::resources::SHAPES.len()
                        + 128)
                        .saturating_mul(rest.len() + 1),
                )?;
                let known = match category {
                    "value" => self.primitive(rest)?,
                    "type" => {
                        rava_core::reserved_type_name(rest)
                            || crate::elaboration::builtin_arity(rest).is_some()
                            || crate::catalog::deferred_type(rest).is_some()
                    }
                    _ => false,
                };
                if !known {
                    let alternatives = if category == "value" {
                        crate::catalog::PRIMITIVES
                            .iter()
                            .map(|p| {
                                self.admit(1)?;
                                self.admit(p.name.len() + 5)?;
                                Ok(format!("Core.{}", p.name))
                            })
                            .collect::<Result<Vec<_>, Diagnostic>>()?
                    } else if category == "type" {
                        crate::catalog::BUILTIN_TYPE_NAMES
                            .iter()
                            .copied()
                            .chain(rava_core::resources::SHAPES.iter().map(|s| s.name))
                            .map(|n| {
                                self.admit(1)?;
                                self.admit(n.len() + 5)?;
                                Ok(format!("Core.{n}"))
                            })
                            .collect::<Result<Vec<_>, Diagnostic>>()?
                    } else {
                        Vec::new()
                    };
                    return Err(self.unknown(name, category, "Core", alternatives, span)?);
                }
                return Ok(if category == "value" { name } else { rest }.into());
            }
            self.lookup(self.aliases.len(), alias.len() + 1)?;
            let Some(domain) = self.aliases.get(alias) else {
                self.admit(self.aliases.len())?;
                for name in self.aliases.keys() {
                    self.admit(name.len())?;
                }
                let at = self
                    .component_span(name, span, 0, alias.len())
                    .unwrap_or(span);
                return Err(self.unknown(
                    alias,
                    "import alias",
                    self.domain,
                    self.aliases
                        .keys()
                        .cloned()
                        .chain(std::iter::once("Core".into()))
                        .collect(),
                    at,
                )?);
            };
            let target = self.namespace(domain)?;
            if !contains(target, rest)? {
                let component = self.component_span(name, span, alias.len() + 1, rest.len());
                return Err(self.unknown(
                    if component.is_some() { rest } else { name },
                    category,
                    domain.domain().expect("import domain"),
                    self.symbol_alternatives(
                        target,
                        category,
                        true,
                        if component.is_some() {
                            None
                        } else {
                            Some(alias)
                        },
                    )?,
                    component.unwrap_or(span),
                )?);
            }
            if !self.symbol_public(target, category, rest)? {
                return Err(d::private(
                    name,
                    category,
                    domain.domain().expect("import domain"),
                    span,
                    self.symbol_origin(target, category, rest)?,
                ));
            }
            self.imported_name(domain, rest, category)
        } else if contains(own, name)? {
            self.qualify(name, category)
        } else if category == "value" && name != "it" && !self.primitive(name)? {
            Err(self.unknown(
                name,
                category,
                self.domain,
                self.symbol_alternatives(own, category, false, None)?,
                span,
            )?)
        } else {
            Ok(name.into())
        }
    }
    fn constructor(&self, name: &str, span: rava_source::Span) -> Result<String, Diagnostic> {
        self.admit(name.len() + 16)?;
        if let Some((owner, case)) = name.rsplit_once('.') {
            return Ok(format!("{}.{case}", self.resolve(owner, "type", span)?));
        }
        let own = self.namespace(self.owner)?;
        self.lookup(own.cases.len(), name.len() + 1)?;
        if let Some(owners) = own.cases.get(name) {
            self.admit(owners.len())?;
            for owner in owners {
                self.admit((owner.len() + name.len() + 2).saturating_mul(4))?;
            }
            if owners.len() != 1 {
                let names = owners
                    .iter()
                    .map(|owner| format!("{owner}.{name}"))
                    .collect::<Vec<_>>();
                let mut e = Explanation::new(Reason::AmbiguousConstructor);
                d::name(&mut e, name, "constructor", Some(span));
                e.fact(
                    FactValue::Alternatives {
                        namespace: "constructor".into(),
                        owner: Some(self.domain.into()),
                        names: names.clone(),
                    },
                    Some(span),
                );
                return Err(d::finish(
                    "E_AMBIGUOUS_CONSTRUCTOR",
                    "R013",
                    format!("`{name}` belongs to more than one type here."),
                    Some(span),
                    e,
                    format!("Name its type: {}.", names.join(", ")),
                ));
            }
            return Ok(format!("{}.{name}", self.qualify(&owners[0], "type")?));
        }
        if ![
            "present",
            "absent",
            "perfect",
            "imperfect",
            rava_syntax::REPLACED_SUCCESS,
        ]
        .contains(&name)
        {
            self.admit(own.cases.len())?;
            for (case, owners) in &own.cases {
                self.admit(case.len() + owners.len())?;
                for owner in owners {
                    self.admit(owner.len() + case.len() + 2)?;
                }
            }
            let names = own
                .cases
                .iter()
                .flat_map(|(case, owners)| {
                    owners.iter().map(move |owner| format!("{owner}.{case}"))
                })
                .collect();
            let mut error = self.unknown(name, "constructor", self.domain, names, span)?;
            error.rule = Some("R013");
            error.notes.push("Use a constructor of a locally declared type, or qualify an imported type through its alias.".into());
            return Err(error);
        }
        Ok(name.into())
    }
    pub(super) fn ty(
        &self,
        ty: &mut ast::Type,
        generic: &BTreeSet<String>,
    ) -> Result<(), Diagnostic> {
        self.admit(1)?;
        match ty {
            ast::Type::Named(n) => {
                if !self.contains(generic, &n.name)? {
                    let carrier = match self.origin {
                        ModuleOrigin::Standard { domain, .. } => {
                            rava_core::standard::carrier(domain, &n.name)
                        }
                        _ => None,
                    };
                    n.name = if let Some(carrier) = carrier {
                        crate::standard_intrinsics::kernel_binding(carrier).into()
                    } else {
                        self.resolve(&n.name, "type", n.span)?
                    };
                }
            }
            ast::Type::Applied(a) => {
                if let Some(rule) = a.name.strip_prefix("$Validated:") {
                    a.name = format!("$Validated:{}", self.resolve(rule, "rule", a.span)?);
                } else if !self.contains(generic, &a.name)? {
                    a.name = self.resolve(&a.name, "type", a.span)?;
                }
                for arg in &mut a.arguments {
                    self.ty(arg, generic)?;
                }
            }
            ast::Type::Function(f) => {
                for (_, t) in &mut f.parameters {
                    self.ty(t, generic)?;
                }
                self.ty(&mut f.result, generic)?;
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn function(
        &self,
        f: &mut ast::Function,
        outer: &BTreeSet<String>,
        generic: &BTreeSet<String>,
        named: bool,
    ) -> Result<(), Diagnostic> {
        self.admit(1)?;
        for p in &f.generics {
            if self.alias_conflict(&p.name)? {
                return Err(self.generic_alias(&p.name, p.span));
            }
        }
        self.copy_names(generic)?;
        for p in &f.generics {
            self.lookup(generic.len() + f.generics.len(), p.name.len() + 1)?;
        }
        let generic = generic
            .union(&f.generics.iter().map(|p| p.name.clone()).collect())
            .cloned()
            .collect();
        if named {
            f.name = self.qualify(&f.name, "value")?;
        }
        let mut locals = self.clone_scope(outer)?;
        for p in &mut f.parameters {
            self.ty(&mut p.ty, &generic)?;
            if let Some(value) = &mut p.default {
                self.expr(value, &BTreeSet::new(), &generic)?;
            }
            self.insert_local(&mut locals, &p.name)?;
        }
        self.ty(&mut f.result, &generic)?;
        self.statements(&mut f.statements, &mut locals, &generic)
    }
    fn statements(
        &self,
        statements: &mut [ast::Statement],
        locals: &mut BTreeSet<String>,
        generic: &BTreeSet<String>,
    ) -> Result<(), Diagnostic> {
        for statement in statements {
            self.admit(1)?;
            match statement {
                ast::Statement::Let {
                    name,
                    annotation,
                    value,
                    ..
                } => {
                    if let Some(t) = annotation {
                        self.ty(t, generic)?;
                    }
                    self.expr(value, locals, generic)?;
                    self.insert_local(locals, name)?;
                }
                ast::Statement::Return(e)
                | ast::Statement::Yield(e)
                | ast::Statement::Perform(e)
                | ast::Statement::Match(e) => self.expr(e, locals, generic)?,
                ast::Statement::LoopExit { value, .. } => {
                    if let Some(e) = value {
                        self.expr(e, locals, generic)?;
                    }
                }
                ast::Statement::ForEach(f) => {
                    self.expr(&mut f.input, locals, generic)?;
                    let mut inner = self.clone_scope(locals)?;
                    self.insert_local(&mut inner, &f.item.0)?;
                    if let Some((name, ..)) = &f.index {
                        self.insert_local(&mut inner, name)?;
                    }
                    self.statements(&mut f.statements, &mut inner, generic)?;
                }
                ast::Statement::CoreExit { .. } | ast::Statement::CoreTrap(_) => {
                    return Err(d::internal(
                        "internal statement in source unit",
                        "R068",
                        statement.span(),
                    ));
                }
            }
        }
        Ok(())
    }
    pub(super) fn expr(
        &self,
        e: &mut ast::Expr,
        locals: &BTreeSet<String>,
        generic: &BTreeSet<String>,
    ) -> Result<(), Diagnostic> {
        use ast::ExprKind as E;
        self.admit(1)?;
        match &mut e.kind {
            E::Missing(_) => {}
            E::Deferred(literal) if literal.kind == "json" => {
                self.admit(literal.origin.text().len().saturating_mul(16))?;
                let parsed = crate::elaboration::tree::parse_literal(literal)?;
                literal.bindings.clear();
                for (name, range) in rava_format::holes(&parsed) {
                    let span = literal
                        .origin
                        .subspan(range.start + 2..range.end - 1)
                        .map_err(|_| d::internal("invalid JSON body origin", "R060", e.span))?;
                    let resolved = if self.contains(locals, name)? {
                        name.into()
                    } else {
                        self.resolve(name, "value", span)?
                    };
                    literal.bindings.push((name.into(), resolved, span));
                }
            }
            E::Deferred(literal)
                if matches!(literal.kind.as_str(), "html" | "markdown" | "jsx") =>
            {
                self.admit(literal.origin.text().len().saturating_mul(16))?;
                literal.bindings.clear();
                for (name, span, component) in crate::elaboration::markup::references(literal)? {
                    // Unknown component functions are diagnosed by the component
                    // checker, which knows their public signature and tag spelling.
                    // Alias lookup and existing private functions retain the ordinary
                    // resolver checks. The reserved marker cannot resolve to a
                    // different module whose domain happens to match this alias.
                    let (owner, local) = if let Some((alias, local)) = name.split_once('.') {
                        self.lookup(self.aliases.len(), alias.len() + 1)?;
                        (self.aliases.get(alias), local)
                    } else {
                        (Some(self.owner), name.as_str())
                    };
                    let target = owner.map(|owner| self.namespace(owner)).transpose()?;
                    let missing_component = component
                        && if let Some(target) = target {
                            !self.contains_symbol(target, "value", local)?
                        } else {
                            false
                        };
                    let resolved = if missing_component {
                        "$unresolved:component".into()
                    } else if !component && self.contains(locals, &name)? {
                        name.clone()
                    } else {
                        self.resolve(&name, "value", span)?
                    };
                    if component && !missing_component {
                        let target = match target {
                            Some(target) => target,
                            None => self.namespace(self.owner)?,
                        };
                        if !self.symbol_public(target, "value", local)? {
                            let mut e = Explanation::new(Reason::ComponentVisibility);
                            d::name(&mut e, &name, "component", Some(span));
                            let declaration = self.symbol_origin(target, "value", local)?;
                            d::requirement(
                                &mut e,
                                "R060",
                                "A JSX component must name a public function.",
                                declaration,
                            );
                            let mut error = d::finish(
                                "E_PRIVATE",
                                "R060",
                                format!("`{name}` is not a public component function."),
                                Some(span),
                                e,
                                "Mark this function public if it is intended to be used as a JSX component.",
                            );
                            if let Some(at) = declaration {
                                d::related(&mut error, at, "The function is declared here.");
                            }
                            return Err(error);
                        }
                    }
                    literal.bindings.push((
                        if component {
                            format!("$component:{name}")
                        } else {
                            name
                        },
                        resolved,
                        span,
                    ));
                }
            }
            E::Deferred(literal) if literal.milestone == 5 => {}
            E::Deferred(literal) => {
                return Err(crate::failures::unavailable(
                    &literal.kind,
                    "literal",
                    literal.milestone,
                    "E_UNAVAILABLE",
                    e.span,
                ));
            }
            E::Name(name) => {
                if !self.contains(locals, name)?
                    && (name.contains('.')
                        || self.contains_symbol(self.namespace(self.owner)?, "value", name)?
                        || self.primitive(name)?)
                {
                    *name = self.resolve(name, "value", e.span)?;
                }
            }
            E::Call {
                name,
                name_span,
                arguments,
            } => {
                // Design 61: a bridge binding exists only in its owner module
                // and is attested here, never resolved as a declaration.
                if let Some(bridge) = self.bridge(locals, name)? {
                    self.standard_calls
                        .borrow_mut()
                        .adapter_calls
                        .push((**name_span, bridge.clone()));
                    for a in arguments {
                        self.expr(&mut a.value, locals, generic)?;
                    }
                    return Ok(());
                }
                let intrinsic = if let ModuleOrigin::Standard {
                    domain,
                    bundle_digest,
                    source_digest,
                } = self.origin
                {
                    if !self.contains(locals, name)? {
                        crate::standard_intrinsics::lookup_private(domain, name).map(|operation| {
                            crate::standard_intrinsics::StandardIntrinsic {
                                operation,
                                domain: domain.clone(),
                                bundle_digest: bundle_digest.clone(),
                                source_digest: source_digest.clone(),
                            }
                        })
                    } else {
                        None
                    }
                } else if self.standard_calls.borrow().test_registration
                    && !self.contains(locals, name)?
                {
                    // Design 112, increment 5: a compilation that enables the
                    // I/O test registration calls its operations by name.
                    crate::standard_intrinsics::lookup_test(name).map(|operation| {
                        crate::standard_intrinsics::StandardIntrinsic {
                            operation,
                            domain: "Rava.IO".into(),
                            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                            source_digest: crate::metadata::digest(self.source.text().as_bytes()),
                        }
                    })
                } else {
                    None
                };
                if let Some(intrinsic) = intrinsic {
                    self.standard_calls
                        .borrow_mut()
                        .push((**name_span, intrinsic));
                } else if name != rava_syntax::HOLE_TEXT && !self.contains(locals, name)? {
                    *name = self.resolve(name, "value", **name_span)?;
                }
                for a in arguments {
                    self.expr(&mut a.value, locals, generic)?;
                }
            }
            E::FunctionRef { name, name_span } => {
                if self.bridge(locals, name)?.is_some() {
                    return Err(crate::package::native::native_error_at(
                        format!(
                            "the bridge binding {name} can only be called; it has no function value"
                        ),
                        rava_source::native::NativeReason::InvalidConfiguration,
                        self.source.name(),
                        *name_span,
                    ));
                }
                if !self.contains(locals, name)? {
                    *name = self.resolve(name, "value", *name_span)?;
                }
            }
            E::Lambda(f) => self.function(f, locals, generic, false)?,
            E::Constructor(c) => {
                c.name = self.constructor(&c.name, c.name_span)?;
                if let Some(v) = &mut c.payload {
                    self.expr(v, locals, generic)?;
                }
            }
            E::Record(r) => {
                r.name = self.resolve(&r.name, "type", r.name_span)?;
                for a in &mut r.fields {
                    self.expr(&mut a.value, locals, generic)?;
                }
            }
            E::Projection(p) => self.expr(&mut p.value, locals, generic)?,
            E::Unary(_, v) | E::Propagate(v) => self.expr(v, locals, generic)?,
            E::Binary(_, a, b) | E::Pair(a, b) => {
                self.expr(a, locals, generic)?;
                self.expr(b, locals, generic)?;
            }
            E::List(v) => {
                for v in v {
                    self.expr(v, locals, generic)?;
                }
            }
            E::Conditional { condition, yes, no } => {
                self.expr(condition, locals, generic)?;
                self.expr(yes, locals, generic)?;
                self.expr(no, locals, generic)?;
            }
            E::Extract(x) => {
                self.expr(&mut x.input, locals, generic)?;
                if let Some(v) = &mut x.index {
                    self.expr(v, locals, generic)?;
                }
            }
            E::Repeat(r) => {
                self.expr(&mut r.initial, locals, generic)?;
                let mut inner = self.clone_scope(locals)?;
                self.insert_local(&mut inner, &r.state)?;
                self.statements(&mut r.statements, &mut inner, generic)?;
            }
            E::Pipeline {
                initial,
                stages,
                result,
            } => {
                self.expr(initial, locals, generic)?;
                for s in stages {
                    self.expr(s, locals, generic)?;
                }
                self.expr(result, locals, generic)?;
            }
            E::Match { subject, arms } => {
                self.expr(subject, locals, generic)?;
                for arm in arms {
                    let mut inner = self.clone_scope(locals)?;
                    // Nested patterns resolve every constructor and bind
                    // every name, left to right (Design 117).
                    let mut patterns = vec![&mut arm.pattern];
                    while let Some(pattern) = patterns.pop() {
                        match &mut pattern.kind {
                            ast::PatternKind::Constructor(c) => {
                                c.name = self.constructor(&c.name, c.name_span)?;
                                if let Some(payload) = &mut c.payload {
                                    patterns.push(payload);
                                }
                            }
                            ast::PatternKind::Pair { left, right } => {
                                patterns.push(right);
                                patterns.push(left);
                            }
                            ast::PatternKind::Name(name) => self.insert_local(&mut inner, name)?,
                            ast::PatternKind::Cons { head, tail } => {
                                self.insert_local(&mut inner, &head.0)?;
                                self.insert_local(&mut inner, &tail.0)?;
                            }
                            ast::PatternKind::Fields(fields) => {
                                for f in fields {
                                    self.insert_local(&mut inner, &f.local)?;
                                }
                            }
                            ast::PatternKind::Literal(v) => self.expr(v, &inner, generic)?,
                            _ => {}
                        }
                    }
                    if let Some(g) = &mut arm.guard {
                        self.expr(g, &inner, generic)?;
                    }
                    self.statements(&mut arm.statements, &mut inner, generic)?;
                }
            }
            E::Narrative(n) => match n.as_mut() {
                ast::NarrativeExpr::Text(_) => {}
                ast::NarrativeExpr::Set { element, values } => {
                    self.ty(element, generic)?;
                    self.expr(values, locals, generic)?;
                }
                ast::NarrativeExpr::Dictionary {
                    key,
                    value,
                    entries,
                } => {
                    self.ty(key, generic)?;
                    self.ty(value, generic)?;
                    for (k, v) in entries {
                        self.expr(k, locals, generic)?;
                        self.expr(v, locals, generic)?;
                    }
                }
                ast::NarrativeExpr::Check {
                    value,
                    rule,
                    rule_span,
                    ..
                } => {
                    self.expr(value, locals, generic)?;
                    *rule = self.resolve(rule, "rule", *rule_span)?;
                }
                ast::NarrativeExpr::ExtractValue { key, input } => {
                    self.expr(key, locals, generic)?;
                    self.expr(input, locals, generic)?;
                }
                ast::NarrativeExpr::ExtractPath { input, .. } => {
                    self.expr(input, locals, generic)?
                }
                ast::NarrativeExpr::Quantifier(q) => {
                    if let ast::QuantifierMode::Count(_, count) = &mut q.mode {
                        self.expr(count, locals, generic)?;
                    }
                    self.expr(&mut q.input, locals, generic)?;
                    let mut inner = self.clone_scope(locals)?;
                    self.insert_local(&mut inner, &q.binding.0)?;
                    self.expr(&mut q.predicate, &inner, generic)?;
                }
                ast::NarrativeExpr::Query(q) => {
                    self.expr(&mut q.input, locals, generic)?;
                    let mut inner = self.clone_scope(locals)?;
                    self.admit(q.binding.0.len() + 1)?;
                    let mut row = q.binding.0.clone();
                    self.insert_local(&mut inner, &row)?;
                    for stage in &mut q.stages {
                        match stage {
                            ast::QueryStage::Filter(e)
                            | ast::QueryStage::Sort(e, _)
                            | ast::QueryStage::Unique(e) => self.expr(e, &inner, generic)?,
                            ast::QueryStage::Take(e) => self.expr(e, locals, generic)?,
                            ast::QueryStage::Map(e, binding)
                            | ast::QueryStage::Group(e, binding) => {
                                self.expr(e, &inner, generic)?;
                                self.lookup(inner.len(), row.len() + 1)?;
                                inner.remove(&row);
                                self.admit(binding.0.len() + 1)?;
                                row = binding.0.clone();
                                self.insert_local(&mut inner, &row)?;
                            }
                            ast::QueryStage::Aggregate(_, e, _) => {
                                if let Some(e) = e {
                                    self.expr(e, &inner, generic)?;
                                }
                            }
                            ast::QueryStage::Join {
                                right,
                                binding,
                                condition,
                                output,
                                ..
                            } => {
                                self.expr(right, locals, generic)?;
                                let mut joined = self.clone_scope(&inner)?;
                                self.insert_local(&mut joined, &binding.0)?;
                                self.expr(condition, &joined, generic)?;
                                self.lookup(inner.len(), row.len() + 1)?;
                                inner.remove(&row);
                                self.admit(output.0.len() + 1)?;
                                row = output.0.clone();
                                self.insert_local(&mut inner, &row)?;
                            }
                        }
                    }
                }
            },
            E::CoreBlock { .. } | E::CoreList(_) | E::Intrinsic(_) => {
                return Err(d::internal(
                    "compiler-only expression in source unit",
                    "R068",
                    e.span,
                ));
            }
            E::String(_) | E::Integer(_) | E::Number(_) | E::Bool(_) | E::Unit => {}
        }
        Ok(())
    }
}
impl Symbols {
    pub(super) fn local(domain: &str, module: &ast::Module) -> Result<Self, Diagnostic> {
        let mut s = Symbols {
            public: module.public.clone(),
            ..Symbols::default()
        };
        let mut add = |name: &str, span, category, kind| -> Result<(), Diagnostic> {
            let set = match category {
                "type" => &mut s.types,
                "rule" => &mut s.rules,
                _ => &mut s.values,
            };
            if !set.insert(name.into()) {
                let previous = s.origins.get(&(category.into(), name.into())).copied();
                let mut e = Explanation::new(Reason::DuplicateDeclaration);
                d::name(&mut e, name, category, Some(span));
                d::requirement(
                    &mut e,
                    "R065",
                    "A declaration name must be unique within its module and namespace.",
                    previous,
                );
                let mut error = d::finish(
                    "E_SCOPE",
                    "R065",
                    format!("`{name}` already names a {category} in `{domain}`."),
                    Some(span),
                    e,
                    "Give these declarations distinct names.",
                );
                if let Some(at) = previous {
                    d::related(&mut error, at, "The conflicting declaration is here.");
                }
                return Err(error);
            }
            s.kinds.insert((category.into(), name.into()), kind);
            s.origins.insert((category.into(), name.into()), span);
            Ok(())
        };
        for r in &module.records {
            add(&r.name, r.name_span, "type", SymbolKind::Record)?;
        }
        for v in &module.variants {
            add(&v.name, v.name_span, "type", SymbolKind::Variant)?;
        }
        for a in &module.aliases {
            add(&a.name, a.name_span, "type", SymbolKind::Alias)?;
        }
        for f in &module.functions {
            add(&f.name, f.name_span, "value", SymbolKind::Function)?;
        }
        for r in &module.rules {
            add(&r.name, r.span, "rule", SymbolKind::Rule)?;
        }
        for c in &module.constants {
            if let ast::Statement::Let { name, span, .. } = c {
                add(name, *span, "value", SymbolKind::Constant)?;
            }
        }
        for v in &module.variants {
            for c in &v.cases {
                s.cases
                    .entry(c.name.clone())
                    .or_default()
                    .push(v.name.clone());
            }
        }
        for import in &module.imports {
            if s.types.contains(&import.alias) {
                return Err(d::alias(
                    &import.alias,
                    import.alias_span,
                    s.origins
                        .get(&("type".into(), import.alias.clone()))
                        .copied(),
                    "An import alias and a local type need distinct names.",
                ));
            }
        }
        Ok(s)
    }
}
