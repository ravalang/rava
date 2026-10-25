//! Surface declaration and lexical-scope information for editor consumers.
//! Types here are written annotations; inferred types come from checked semantic facts.
use rava_source::Span;
use rava_syntax::{self as ast, ExprKind as E, Statement as S};
use std::{ops::Range, sync::Arc};

pub(crate) fn parameter_display(ty: &str, default: Option<&ast::Expr>) -> String {
    fn quoted(value: &str) -> String {
        use std::fmt::Write;
        let mut result = String::from("\"");
        for c in value.chars() {
            match c {
                '"' => result.push_str("\\\""),
                '\\' => result.push_str("\\\\"),
                '\n' => result.push_str("\\n"),
                '\r' => result.push_str("\\r"),
                '\t' => result.push_str("\\t"),
                '$' => result.push_str("$$"),
                c if c.is_control() => write!(result, "\\u{{{:x}}}", c as u32).unwrap(),
                c => result.push(c),
            }
        }
        result.push('"');
        result
    }
    fn literal(value: &ast::Expr) -> String {
        match &value.kind {
            E::String(s) => quoted(s),
            E::Integer(s) | E::Number(s) => s.clone(),
            E::Bool(value) => value.to_string(),
            E::Unit => "()".into(),
            E::List(_) => "[]".into(),
            E::Constructor(case) => case.name.clone(),
            E::Unary(op, value) => format!(
                "{}{}",
                if *op == ast::Unary::Negate { "-" } else { "+" },
                literal(value)
            ),
            E::Narrative(n) => match n.as_ref() {
                ast::NarrativeExpr::Text(s) => format!("text{}", quoted(s)),
                _ => unreachable!("checked constant default"),
            },
            _ => unreachable!("checked constant default"),
        }
    }
    default.map_or_else(
        || ty.to_owned(),
        |value| format!("{ty} default {}", literal(value)),
    )
}

/// Complete retained syntax for one original editor copy. Borrowed source
/// fragments keep their exact original arena and version authority.
pub fn syntax_metadata_bytes(
    module: &ast::Module,
    source: &rava_source::SourceSnapshot,
    maximum: usize,
) -> Result<usize, rava_source::Diagnostic> {
    let inline = std::mem::size_of::<ast::Module>() + 2 * std::mem::size_of::<usize>();
    let remaining = maximum.checked_sub(inline).ok_or_else(|| {
        crate::package::diagnostics::limit(
            "editor syntax metadata bytes",
            maximum as u64,
            inline as u64,
            source.span(0..0).ok(),
        )
    })?;
    let receipt = crate::elaboration::checked_rows::syntax_receipt::original_module_receipt(
        module, source, remaining,
    )?;
    Ok(inline + receipt.heap_bytes)
}

pub fn inferred_bindings(module: ast::Module) -> Vec<(Span, String)> {
    crate::elaboration::editor_binding_types(module)
}

pub(crate) fn inferred_bindings_with_standard(
    module: ast::Module,
    calls: &crate::standard_intrinsics::Calls,
) -> Vec<(Span, String)> {
    crate::elaboration::editor_binding_types_with_standard(module, calls)
}

/// Canonical argument compatibility for the current source snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compatibility {
    Compatible,
    Incompatible,
    Unknown,
}
#[derive(Clone, Debug)]
pub struct CallAssistance {
    pub parameters: Vec<(String, String)>,
    pub result: String,
    pub effects: Vec<String>,
    pub expected: Option<String>,
    pub candidates: Vec<(Span, Compatibility)>,
}

/// Current linked declarations and compiler-resolved binding types for field assistance.
#[derive(Clone, Debug)]
pub struct ReceiverContext {
    checked: crate::elaboration::EditorReceivers,
    sources: Option<Arc<crate::package::local::CheckedSourceGraph>>,
}
impl ReceiverContext {
    pub fn from_module(module: ast::Module) -> Option<Self> {
        crate::elaboration::EditorReceivers::new(module, &Default::default()).map(|checked| Self {
            checked,
            sources: None,
        })
    }
    pub fn from_source(module: ast::Module, source: &rava_source::SourceSnapshot) -> Option<Self> {
        let calls = crate::standalone_calls(source, &module);
        crate::elaboration::EditorReceivers::new(module, &calls).map(|checked| Self {
            checked,
            sources: None,
        })
    }
    pub fn from_package(package: &crate::package::Package) -> Option<Self> {
        let (module, calls) = package.linked_with_standard(false, None).ok()?;
        crate::elaboration::EditorReceivers::new(module, &calls).map(|checked| Self {
            checked,
            sources: package.resolved_sources_arc(),
        })
    }
    pub fn call_assistance(
        &self,
        callee: Span,
        cursor: Span,
        active_label: Option<&str>,
        candidates: &[Span],
    ) -> Option<CallAssistance> {
        let Some(graph) = &self.sources else {
            return self
                .checked
                .call_assistance(callee, cursor, active_label, candidates);
        };
        if candidates.len() > 256
            || callee.file() != cursor.file()
            || callee.revision() != cursor.revision()
        {
            return None;
        }
        // Three bounded binary lookups and range validation per mapped span,
        // followed by a candidate copy and the returned original-span rewrite.
        let lookup = graph.sources().len().max(1).ilog2() as usize + 1;
        let mapping_work = (candidates.len() + 2) * (3 * lookup + 4)
            + candidates.len() * (std::mem::size_of::<Span>().div_ceil(8) + 2);
        let callee = self.representative(callee)?;
        let cursor = self.representative(cursor)?;
        let mut mapped = Vec::new();
        mapped.try_reserve_exact(candidates.len()).ok()?;
        for candidate in candidates {
            mapped.push(self.representative(*candidate)?);
        }
        let mut result = self.checked.call_assistance_with_work(
            callee,
            cursor,
            active_label,
            &mapped,
            mapping_work,
        )?;
        if result.candidates.len() != candidates.len() {
            return None;
        }
        for ((returned, _), (mapped, original)) in result
            .candidates
            .iter_mut()
            .zip(mapped.iter().zip(candidates))
        {
            if returned != mapped {
                return None;
            }
            *returned = *original;
        }
        Some(result)
    }
    pub fn inferred_bindings(&self) -> Vec<(Span, String)> {
        self.checked.inferred_bindings()
    }
    pub fn binding_count(&self) -> usize {
        self.checked.binding_count()
    }
    /// Borrowed representative ranges from this immutable checked context.
    pub fn binding_spans(&self) -> impl ExactSizeIterator<Item = Span> + '_ {
        self.checked.binding_spans()
    }
    /// Transfer one bounded type at a time. The callback's first failure stops
    /// rendering; external storage shares the resolved presentation allowance.
    pub fn visit_inferred_bindings(
        &self,
        extra_retained_bytes: usize,
        maximum_work: usize,
        visit: impl FnMut(Span, String) -> Result<(), rava_source::Diagnostic>,
    ) -> Result<(), rava_source::Diagnostic> {
        self.checked
            .visit_inferred_bindings(extra_retained_bytes, maximum_work, visit)
    }
    pub fn fields(&self, binding: Span, path: &[String], access: Span) -> Vec<(String, String)> {
        let (Some(binding), Some(access)) =
            (self.representative(binding), self.representative(access))
        else {
            return Vec::new();
        };
        self.checked.fields(binding, path, access)
    }
    pub fn contract(
        &self,
        binding: Span,
        access: Span,
        known: &std::collections::BTreeMap<
            rava_source::identity::InlineType,
            crate::metadata::NamedTypeContract,
        >,
    ) -> Option<crate::metadata::NamedTypeContract> {
        self.checked.contract(
            self.representative(binding)?,
            self.representative(access)?,
            known,
        )
    }
    fn representative(&self, span: Span) -> Option<Span> {
        let Some(graph) = &self.sources else {
            return Some(span);
        };
        let original = graph.source(crate::package::local::PhysicalSourceId {
            file: span.file(),
            revision: span.revision(),
        })?;
        original.snapshot().slice(span).ok()?;
        let representative = graph.source(original.representative())?;
        representative.snapshot().span(span.range()).ok()
    }
}

/// Query the ordinary compiler field resolver using a canonical Rava type.
pub fn field_types(module: &ast::Module, ty: &str) -> Vec<(String, String)> {
    let text = format!("def inspect(value of {ty}) ret Unit =\n  return ()\n");
    let Ok(source) = rava_source::SourceStore::default().add(
        "editor type",
        text.as_bytes(),
        rava_source::SourceLimit::default(),
    ) else {
        return Vec::new();
    };
    let Ok(parsed) = ast::parse(&source) else {
        return Vec::new();
    };
    let parameter = &parsed.functions[0].parameters[0];
    crate::elaboration::editor_field_types(module, &parameter.ty, parameter.span)
}

#[derive(Clone, Debug)]
pub struct Symbol {
    pub name: String,
    pub role: &'static str,
    pub span: Span,
    pub scope: Range<usize>,
    pub available_after: usize,
    pub ty: Option<String>,
    pub parameters: Vec<(String, String)>,
    pub effects: Vec<String>,
    pub public: bool,
    pub owner: Option<String>,
    pub inferred: bool,
}
impl Symbol {
    fn new(
        name: &str,
        role: &'static str,
        span: Span,
        scope: Range<usize>,
        ty: Option<String>,
    ) -> Self {
        Self {
            name: name.into(),
            role,
            span,
            scope,
            available_after: 0,
            ty,
            parameters: vec![],
            effects: vec![],
            public: false,
            owner: None,
            inferred: false,
        }
    }
    pub fn visible(&self, byte: usize) -> bool {
        self.scope.start <= byte && byte <= self.scope.end && self.available_after <= byte
    }
    pub fn signature(&self) -> String {
        let mut value = format!(
            "{}\n({})\n→ {}",
            self.name,
            self.parameters
                .iter()
                .map(|(label, ty)| format!("{label}: {ty}"))
                .collect::<Vec<_>>()
                .join(", "),
            self.ty.as_deref().unwrap_or("?")
        );
        if !self.effects.is_empty() {
            value.push_str(&format!("\nrequires [{}]", self.effects.join(", ")));
        }
        value
    }
}
pub fn display_type(ty: &ast::Type) -> String {
    match ty {
        ast::Type::Int => "Int".into(),
        ast::Type::Number => "Number".into(),
        ast::Type::Bool => "Bool".into(),
        ast::Type::String => "String".into(),
        ast::Type::Unit => "Unit".into(),
        ast::Type::Named(n) => n.name.clone(),
        ast::Type::Applied(a) => application(
            &a.name,
            &a.arguments.iter().map(display_type).collect::<Vec<_>>(),
        ),
        ast::Type::Function(f) => format!(
            "Function ({}) ret ({}) requires [{}]",
            f.parameters
                .iter()
                .map(|(l, t)| format!("{l} of {}", display_type(t)))
                .collect::<Vec<_>>()
                .join(", "),
            display_type(&f.result),
            f.effects.join(", ")
        ),
    }
}
fn application(name: &str, args: &[String]) -> String {
    if args.is_empty() {
        return name.into();
    }
    if let Some(rule) = name.strip_prefix("$Validated:") {
        return format!("Validated of ({}) by {rule}", args[0]);
    }
    let separator = match name {
        "Outcome" => " because ",
        "Pair" => " and ",
        "Dictionary" => " to ",
        _ => ", ",
    };
    format!(
        "{name} of {}",
        args.iter()
            .map(|a| if a.contains(' ') {
                format!("({a})")
            } else {
                a.clone()
            })
            .collect::<Vec<_>>()
            .join(separator)
    )
}
pub fn catalog_type(ty: &str) -> String {
    let Some((name, rest)) = ty.split_once('<') else {
        return ty.into();
    };
    let Some(rest) = rest.strip_suffix('>') else {
        return ty.into();
    };
    let mut depth = 0;
    let mut start = 0;
    let mut args = Vec::new();
    for (i, c) in rest.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => {
                args.push(catalog_type(rest[start..i].trim()));
                start = i + 1;
            }
            _ => {}
        }
    }
    args.push(catalog_type(rest[start..].trim()));
    application(name, &args)
}

pub fn symbols(module: &ast::Module, bytes: usize) -> Vec<Symbol> {
    let scope = 0..bytes;
    let mut out = Vec::new();
    for f in &module.functions {
        let mut s = Symbol::new(
            &f.name,
            "function",
            f.span,
            scope.clone(),
            Some(display_type(&f.result)),
        );
        s.parameters = f
            .parameters
            .iter()
            .map(|p| {
                (
                    p.label.clone(),
                    parameter_display(&display_type(&p.ty), p.default.as_ref()),
                )
            })
            .collect();
        s.effects = f.effects.clone();
        s.public = module.public.contains(&format!("value:{}", f.name));
        out.push(s);
        function(f, &mut out);
    }
    for record in &module.records {
        let public = module.public.contains(&format!("type:{}", record.name));
        let mut s = Symbol::new(
            &record.name,
            "record",
            record.name_span,
            scope.clone(),
            Some(record.name.clone()),
        );
        s.public = public;
        out.push(s);
        for field in &record.fields {
            let mut s = Symbol::new(
                &field.name,
                "field",
                field.span,
                scope.clone(),
                Some(display_type(&field.ty)),
            );
            s.owner = Some(record.name.clone());
            s.public = public && record.closed_span.is_none() && field.private_span.is_none();
            out.push(s);
        }
    }
    for variant in &module.variants {
        let public = module.public.contains(&format!("type:{}", variant.name));
        let mut s = Symbol::new(
            &variant.name,
            "variant",
            variant.name_span,
            scope.clone(),
            Some(variant.name.clone()),
        );
        s.public = public;
        out.push(s);
        for case in &variant.cases {
            let mut s = Symbol::new(
                &format!("{}.{}", variant.name, case.name),
                "constructor",
                case.span,
                scope.clone(),
                Some(variant.name.clone()),
            );
            s.owner = Some(variant.name.clone());
            s.public = public && variant.closed_span.is_none();
            out.push(s);
        }
    }
    for alias in &module.aliases {
        let mut s = Symbol::new(
            &alias.name,
            "alias",
            alias.name_span,
            scope.clone(),
            Some(display_type(&alias.target)),
        );
        s.public = module.public.contains(&format!("type:{}", alias.name));
        out.push(s);
    }
    for noun in &module.nouns {
        let mut s = Symbol::new(
            &noun.name,
            "noun",
            noun.span,
            scope.clone(),
            Some(display_type(&noun.ty)),
        );
        s.public = module.public.contains(&format!("noun:{}", noun.name));
        out.push(s);
    }
    for member in &module.members {
        let mut s = Symbol::new(
            &member.name,
            "members",
            member.span,
            scope.clone(),
            Some(display_type(&member.ty)),
        );
        s.public = module.public.contains(&format!("members:{}", member.name));
        out.push(s);
    }
    for rule in &module.rules {
        let mut s = Symbol::new(
            &rule.name,
            "rule",
            rule.span,
            scope.clone(),
            match &rule.body {
                ast::RuleBody::Predicate { subject, .. } => Some(display_type(subject)),
                _ => None,
            },
        );
        s.public = module.public.contains(&format!("rule:{}", rule.name));
        out.push(s);
    }
    let start = out.len();
    statements(&module.constants, scope, &mut out);
    for symbol in &mut out[start..] {
        if module
            .constants
            .iter()
            .any(|statement| matches!(statement,S::Let{span,..} if *span==symbol.span))
        {
            symbol.role = "constant";
            symbol.available_after = 0;
        }
    }
    out
}
fn function(f: &ast::Function, out: &mut Vec<Symbol>) {
    let scope = f.span.range();
    for p in &f.parameters {
        out.push(Symbol::new(
            &p.name,
            "parameter",
            p.name_span,
            scope.clone(),
            Some(display_type(&p.ty)),
        ));
    }
    for generic in &f.generics {
        out.push(Symbol::new(
            &generic.name,
            "type_parameter",
            generic.span,
            scope.clone(),
            Some(generic.name.clone()),
        ));
    }
    statements(&f.statements, scope, out);
}
fn binding(name: &str, span: Span, scope: Range<usize>, out: &mut Vec<Symbol>) {
    out.push(Symbol::new(name, "local", span, scope, None));
}
fn statements(body: &[S], scope: Range<usize>, out: &mut Vec<Symbol>) {
    for statement in body {
        match statement {
            S::Let {
                name,
                span,
                annotation,
                value,
            } => {
                expr(value, out);
                let mut s = Symbol::new(
                    name,
                    "local",
                    *span,
                    scope.clone(),
                    annotation.as_ref().map(display_type),
                );
                s.available_after = value.span.range().end;
                s.inferred = annotation.is_none();
                out.push(s);
            }
            S::ForEach(f) => {
                expr(&f.input, out);
                let inside = f.input.span.range().end..f.span.range().end;
                binding(&f.item.0, f.item.1, inside.clone(), out);
                if let Some((name, span, _)) = &f.index {
                    out.push(Symbol::new(
                        name,
                        "local",
                        *span,
                        inside.clone(),
                        Some("Int".into()),
                    ));
                }
                statements(&f.statements, inside, out);
            }
            S::Return(e)
            | S::Yield(e)
            | S::Perform(e)
            | S::Match(e)
            | S::CoreExit { value: e, .. } => expr(e, out),
            S::LoopExit { value: Some(e), .. } => expr(e, out),
            _ => {}
        }
    }
}
fn pattern(p: &ast::Pattern, scope: Range<usize>, out: &mut Vec<Symbol>) {
    match &p.kind {
        ast::PatternKind::Cons { head, tail } => {
            binding(&head.0, head.1, scope.clone(), out);
            binding(&tail.0, tail.1, scope, out);
        }
        ast::PatternKind::Pair { left, right } => {
            pattern(left, scope.clone(), out);
            pattern(right, scope, out);
        }
        ast::PatternKind::Constructor(c) => {
            if let Some(payload) = &c.payload {
                pattern(payload, scope, out)
            }
        }
        ast::PatternKind::Name(n) => binding(n, p.span, scope, out),
        ast::PatternKind::Fields(fields) => {
            for f in fields {
                binding(&f.local, f.local_span, scope.clone(), out)
            }
        }
        _ => {}
    }
}
fn expr(e: &ast::Expr, out: &mut Vec<Symbol>) {
    match &e.kind {
        E::Lambda(f) => function(f, out),
        E::List(values) => {
            for e in values {
                expr(e, out)
            }
        }
        E::Pair(a, b) | E::Binary(_, a, b) => {
            expr(a, out);
            expr(b, out)
        }
        E::Propagate(e) | E::Unary(_, e) => expr(e, out),
        E::Extract(e) => {
            expr(&e.input, out);
            if let Some(i) = &e.index {
                expr(i, out)
            }
        }
        E::Constructor(c) => {
            if let Some(p) = &c.payload {
                expr(p, out)
            }
        }
        E::Record(r) => {
            for f in &r.fields {
                expr(&f.value, out)
            }
        }
        E::Projection(p) => expr(&p.value, out),
        E::Repeat(r) => {
            expr(&r.initial, out);
            let scope = r.initial.span.range().end..e.span.range().end;
            binding(&r.state, r.state_span, scope.clone(), out);
            statements(&r.statements, scope, out)
        }
        E::Match { subject, arms } => {
            expr(subject, out);
            for arm in arms {
                let scope = arm.span.range();
                pattern(&arm.pattern, scope.clone(), out);
                if let Some(g) = &arm.guard {
                    expr(g, out)
                }
                statements(&arm.statements, scope, out)
            }
        }
        E::Pipeline {
            initial,
            stages,
            result,
        } => {
            expr(initial, out);
            for s in stages {
                expr(s, out)
            }
            expr(result, out)
        }
        E::Call { arguments, .. } => {
            for a in arguments {
                expr(&a.value, out)
            }
        }
        E::Conditional { condition, yes, no } => {
            expr(condition, out);
            expr(yes, out);
            expr(no, out)
        }
        E::CoreBlock {
            statements: body,
            result,
        } => {
            statements(body, e.span.range(), out);
            expr(result, out)
        }
        E::Narrative(n) => match n.as_ref() {
            ast::NarrativeExpr::Query(q) => {
                expr(&q.input, out);
                let mut name = &q.binding.0;
                let mut span = q.binding.1;
                let mut start = q.input.span.range().end;
                for stage in &q.stages {
                    let end = stage.span().range().end;
                    binding(name, span, start..end, out);
                    match stage {
                        ast::QueryStage::Map(v, b) | ast::QueryStage::Group(v, b) => {
                            expr(v, out);
                            name = &b.0;
                            span = b.1;
                        }
                        ast::QueryStage::Filter(v)
                        | ast::QueryStage::Sort(v, _)
                        | ast::QueryStage::Take(v)
                        | ast::QueryStage::Unique(v) => expr(v, out),
                        ast::QueryStage::Join {
                            right,
                            binding: b,
                            condition,
                            output,
                            ..
                        } => {
                            expr(right, out);
                            binding(&b.0, b.1, condition.span.range(), out);
                            expr(condition, out);
                            name = &output.0;
                            span = output.1
                        }
                        ast::QueryStage::Aggregate(_, v, _) => {
                            if let Some(v) = v {
                                expr(v, out)
                            }
                        }
                    }
                    start = end;
                }
            }
            ast::NarrativeExpr::Quantifier(q) => {
                expr(&q.input, out);
                binding(&q.binding.0, q.binding.1, q.predicate.span.range(), out);
                expr(&q.predicate, out)
            }
            ast::NarrativeExpr::Check { value, .. }
            | ast::NarrativeExpr::Set { values: value, .. } => expr(value, out),
            _ => {}
        },
        _ => {}
    }
}

#[cfg(test)]
mod physical_tests;
#[cfg(test)]
mod syntax_tests;
