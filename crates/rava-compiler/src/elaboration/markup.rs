//! Native markup literals become ordinary checked expressions with retained origins.
use super::*;
use rava_format::{
    Value,
    markup::{
        self as m,
        html::{self, AttributeValue, Node},
        markdown::{self, Context as MdContext, Part},
    },
};
fn diagnostic(d: &ast::DeferredLiteral, e: m::Error) -> Diagnostic {
    document_diagnostics::markup(d, e)
}
fn origin(d: &ast::DeferredLiteral) -> Result<(), Diagnostic> {
    if d.origin.text() != d.value {
        Err(document_diagnostics::internal(
            document_diagnostics::format_name(&d.kind),
            "R059",
            "markup body differs from retained source",
            d.origin.span(),
        ))
    } else {
        Ok(())
    }
}
pub(crate) fn references(
    d: &ast::DeferredLiteral,
) -> Result<Vec<(String, Span, bool)>, Diagnostic> {
    origin(d)?;
    let mut refs = vec![];
    fn walk(nodes: &[Node], d: &ast::DeferredLiteral, refs: &mut Vec<(String, Span, bool)>) {
        for n in nodes {
            match n {
                Node::Hole(h) => refs.push((
                    h.name.clone(),
                    d.origin
                        .subspan(h.range.start + 2..h.range.end - 1)
                        .unwrap(),
                    false,
                )),
                Node::Element {
                    name,
                    attributes,
                    children,
                    range,
                    ..
                } => {
                    if name.as_bytes().first().is_some_and(u8::is_ascii_uppercase) {
                        refs.push((
                            component_name(name),
                            d.origin
                                .subspan(range.start + 1..range.start + 1 + name.len())
                                .unwrap(),
                            true,
                        ));
                    }
                    for a in attributes {
                        if let AttributeValue::Hole(h) = &a.value {
                            refs.push((
                                h.name.clone(),
                                d.origin
                                    .subspan(h.range.start + 2..h.range.end - 1)
                                    .unwrap(),
                                false,
                            ));
                        }
                    }
                    walk(children, d, refs)
                }
                _ => {}
            }
        }
    }
    if d.kind == "markdown" {
        for part in markdown::template(&d.value).map_err(|e| diagnostic(d, e))? {
            if let Part::Hole(h, _) = part {
                refs.push((
                    h.name,
                    d.origin
                        .subspan(h.range.start + 2..h.range.end - 1)
                        .unwrap(),
                    false,
                ));
            }
        }
    } else {
        walk(
            &html::parse(&d.value, true, d.kind == "jsx", None).map_err(|e| diagnostic(d, e))?,
            d,
            &mut refs,
        );
    }
    Ok(refs)
}
fn component_name(name: &str) -> String {
    let (prefix, last) = name.rsplit_once('.').map_or(("", name), |(p, n)| (p, n));
    let mut result = String::new();
    if !prefix.is_empty() {
        result.push_str(prefix);
        result.push('.');
    }
    if let Some(first) = last.chars().next() {
        result.push(first.to_ascii_lowercase());
        result.push_str(&last[first.len_utf8()..]);
    }
    result
}
fn expr(kind: Kind, ty: Ty, span: Span) -> Expr {
    Expr {
        kind,
        ty,
        span,
        exits: local(),
    }
}
fn text(value: &str, span: Span) -> Expr {
    expr(
        Kind::Literal(ast::ExprKind::String(value.into())),
        Ty::String,
        span,
    )
}
fn list(values: Vec<Expr>, ty: Ty, span: Span) -> Expr {
    expr(Kind::List(values), Ty::list(ty), span)
}
fn named(name: &str) -> Ty {
    Ty::named(name, vec![])
}
fn data_string(value: Expr) -> Expr {
    let span = value.span;
    expr(
        Kind::Construct {
            case: 3,
            payload: Some(Box::new(value)),
        },
        named("DataNode"),
        span,
    )
}
fn data_array(values: Vec<Expr>, span: Span) -> Expr {
    expr(
        Kind::Construct {
            case: 4,
            payload: Some(Box::new(list(values, named("DataNode"), span))),
        },
        named("DataNode"),
        span,
    )
}
fn data(v: &Value, span: Span) -> Expr {
    match v {
        Value::String(s) => data_string(text(s, span)),
        Value::Array(v) => data_array(v.iter().map(|v| data(v, span)).collect(), span),
        _ => unreachable!("markup schema consists of arrays and strings"),
    }
}
impl Checker<'_> {
    fn markup_call(&self, code: u32, args: Vec<Expr>, out: Ty, span: Span) -> Expr {
        let op = rava_core::resources::OPERATIONS
            .iter()
            .find(|o| o.code == code)
            .unwrap();
        let mut value = self.internal_call(
            &format!("_collection_{code}"),
            op.parameters
                .iter()
                .map(|p| p.0.to_owned())
                .zip(args)
                .collect(),
            out,
            0,
        );
        value.span = span;
        value
    }
    /// A hole in a string literal: a String as it is, a Text's plain text, a
    /// whole number in decimal, a Number as results show it, a Bool as `true` or `false`.
    pub(super) fn hole_text(&mut self, value: Expr, name: &str) -> Result<Expr, Diagnostic> {
        let span = value.span;
        let ty = self.solver.resolve_checked(&value.ty, span)?;
        let number = |checker: &Self, value: Expr| {
            let mut out = checker.internal_call(
                "_collection_441",
                vec![("value".into(), value)],
                Ty::String,
                0,
            );
            out.span = span;
            out
        };
        Ok(match ty {
            Ty::String => value,
            Ty::Named(ref n, _) if n == "Text" => self.markup_call(71, vec![value], Ty::String, span),
            Ty::Number => number(self, value),
            Ty::Int => {
                let value = self.internal_call(
                    "as number",
                    vec![("value".into(), value)],
                    Ty::Number,
                    0,
                );
                number(self, value)
            }
            Ty::Named(ref n, _) if n == "Nat" => {
                let mut out = self.internal_call(
                    "_collection_400",
                    vec![("value".into(), value)],
                    Ty::String,
                    0,
                );
                out.span = span;
                out
            }
            Ty::Bool => {
                let exits = value.exits.clone();
                Expr {
                    kind: Kind::Conditional(
                        Box::new(value),
                        Box::new(text("true", span)),
                        Box::new(text("false", span)),
                    ),
                    ty: Ty::String,
                    span,
                    exits,
                }
            }
            other => {
                return Err(control_diagnostics::hole_type(
                    self.presentation_context(),
                    name,
                    &other,
                    span,
                ));
            }
        })
    }
    fn markup_hole(
        &mut self,
        h: &m::Hole,
        d: &ast::DeferredLiteral,
        ctx: &mut Context,
    ) -> Result<Expr, Diagnostic> {
        let span = d
            .origin
            .subspan(h.range.start + 2..h.range.end - 1)
            .map_err(|_| {
                document_diagnostics::internal(
                    document_diagnostics::format_name(&d.kind),
                    "R060",
                    "invalid markup hole origin",
                    d.origin.span(),
                )
            })?;
        let name = d
            .bindings
            .iter()
            .find(|(n, _, _)| n == &h.name)
            .map_or(h.name.as_str(), |(_, r, _)| r.as_str());
        self.expr(
            &ast::Expr::new(ast::ExprKind::Name(name.into()), span),
            ctx,
            None,
        )
    }
    fn markup_text(
        &mut self,
        value: Expr,
        d: &ast::DeferredLiteral,
        context: &str,
        accepted: &[&str],
    ) -> Result<Expr, Diagnostic> {
        let ty = self.solver.resolve_checked(&value.ty, value.span)?;
        match ty {
            Ty::String => Ok(value),
            Ty::Named(ref n, _) if n == "Text" => {
                Ok(self.markup_call(71, vec![value.clone()], Ty::String, value.span))
            }
            _ => Err(document_diagnostics::insertion(
                self.presentation_context(),
                document_diagnostics::format_name(&d.kind),
                context,
                &ty,
                accepted,
                value.span,
            )),
        }
    }
    pub(super) fn markup_literal(
        &mut self,
        d: &ast::DeferredLiteral,
        ctx: &mut Context,
        expected: Option<Ty>,
        span: Span,
    ) -> Result<Expr, Diagnostic> {
        origin(d)?;
        let mut value = if d.kind == "markdown" {
            self.markdown_literal(d, ctx)?
        } else {
            let nodes =
                html::parse(&d.value, true, d.kind == "jsx", None).map_err(|e| diagnostic(d, e))?;
            let mut steps = vec![];
            let result = self.markup_nodes(&nodes, d, ctx, d.kind == "jsx", span, &mut steps)?;
            if steps.is_empty() {
                result
            } else {
                let mut steps = steps.into_iter();
                let (mut subject, initial) = steps.next().unwrap();
                let mut stages = vec![];
                for (next, value) in steps {
                    stages.push((subject, value));
                    subject = next;
                }
                expr(
                    Kind::Pipeline {
                        initial: Box::new(initial),
                        stages,
                        subject,
                        result: Box::new(result.clone()),
                    },
                    result.ty,
                    span,
                )
            }
        };
        if let Some(expected) = expected {
            self.solver.unify(&value.ty, &expected, span)?;
        }
        value.span = span;
        Ok(value)
    }
    fn markup_temp(&mut self, value: Expr, steps: &mut Vec<(Binding, Expr)>) -> Expr {
        let binding = self.binding("markup", value.ty.clone(), value.span);
        let result = expr(Kind::Binding(binding.clone()), value.ty.clone(), value.span);
        steps.push((binding, value));
        result
    }
    fn markup_nodes(
        &mut self,
        nodes: &[Node],
        d: &ast::DeferredLiteral,
        ctx: &mut Context,
        jsx: bool,
        span: Span,
        steps: &mut Vec<(Binding, Expr)>,
    ) -> Result<Expr, Diagnostic> {
        enum Work<'a> {
            Node(&'a Node),
            Intrinsic(&'a str, Expr, usize, Span),
            Component(Box<Target>, Expr, usize, Span),
            Fragment(usize, Span),
        }
        let mut work: Vec<_> = nodes.iter().rev().map(Work::Node).collect();
        let mut values = vec![];
        while let Some(next) = work.pop() {
            let value = match next {
                Work::Node(Node::Text(t)) => self.markup_call(
                    if jsx { 83 } else { 88 },
                    vec![text(t, span)],
                    named(if jsx { "Ui" } else { "Html" }),
                    span,
                ),
                Work::Node(Node::Hole(h)) => {
                    let value = self.markup_hole(h, d, ctx)?;
                    let ty = self.solver.resolve_checked(&value.ty, value.span)?;
                    let out = named(if jsx { "Ui" } else { "Html" });
                    if ty == out {
                        value
                    } else {
                        let value = self.markup_text(
                            value,
                            d,
                            "content",
                            if jsx {
                                &["String", "Text", "Ui"]
                            } else {
                                &["String", "Text", "Html"]
                            },
                        )?;
                        self.markup_call(if jsx { 83 } else { 88 }, vec![value], out, span)
                    }
                }
                Work::Node(Node::Element {
                    name,
                    attributes,
                    children,
                    range,
                    closing,
                }) => {
                    let at = d.origin.subspan(range.clone()).unwrap_or(span);
                    if jsx && name.is_empty() {
                        work.push(Work::Fragment(children.len(), at));
                    } else if jsx && name.as_bytes()[0].is_ascii_uppercase() {
                        let (target, props) = self
                            .markup_component(name, attributes, range, d, ctx, steps)
                            .map_err(|mut error| {
                                if let Some(e) = &mut error.explanation
                                    && e.reason == rava_source::diagnostic::Reason::UnknownComponent
                                    && let Some(closing) = closing
                                        .as_ref()
                                        .and_then(|range| d.origin.subspan(range.clone()).ok())
                                {
                                    for proposal in &mut e.proposals {
                                        if let Some(edit) = proposal.edits.first() {
                                            proposal.edits.push(
                                                rava_source::diagnostic::SourceEdit {
                                                    span: closing,
                                                    replacement: edit.replacement.clone(),
                                                },
                                            );
                                        }
                                    }
                                }
                                error
                            })?;
                        work.push(Work::Component(Box::new(target), props, children.len(), at));
                    } else {
                        let mut attrs = vec![];
                        for attr in attributes {
                            let at = d.origin.subspan(attr.range.clone()).unwrap_or(span);
                            let (code, value) = match &attr.value {
                                AttributeValue::Text(t) => (91, text(t, at)),
                                AttributeValue::Url(u) => (
                                    92,
                                    self.markup_call(
                                        95,
                                        vec![text(&u.text, at)],
                                        named("SafeUrl"),
                                        at,
                                    ),
                                ),
                                AttributeValue::Hole(h) => {
                                    let value = self.markup_hole(h, d, ctx)?;
                                    let url = html::url_attribute(name, &attr.name);
                                    let expected = if url { named("SafeUrl") } else { Ty::String };
                                    let actual =
                                        self.solver.resolve_checked(&value.ty, value.span)?;
                                    self.solver.unify(&actual, &expected, value.span).map_err(
                                        |error| {
                                            if error.code == "E_LIMIT" {
                                                return error;
                                            }
                                            document_diagnostics::insertion(
                                                self.presentation_context(),
                                                document_diagnostics::format_name(&d.kind),
                                                &format!("attribute `{}` on <{name}>", attr.name),
                                                &actual,
                                                if url { &["SafeUrl"] } else { &["String"] },
                                                value.span,
                                            )
                                        },
                                    )?;
                                    (if url { 92 } else { 91 }, value)
                                }
                            };
                            attrs.push(self.markup_call(
                                code,
                                vec![text(&attr.name, at), value],
                                named("MarkupAttribute"),
                                at,
                            ));
                        }
                        let attrs =
                            self.markup_temp(list(attrs, named("MarkupAttribute"), at), steps);
                        work.push(Work::Intrinsic(name, attrs, children.len(), at));
                    }
                    work.extend(children.iter().rev().map(Work::Node));
                    continue;
                }
                Work::Fragment(count, at) => {
                    let children = values.split_off(values.len() - count);
                    self.markup_call(84, vec![list(children, named("Ui"), at)], named("Ui"), at)
                }
                Work::Component(target, props, count, at) => {
                    let children = values.split_off(values.len() - count);
                    expr(
                        Kind::Call {
                            target: *target,
                            arguments: vec![
                                ("properties".into(), props),
                                ("children".into(), list(children, named("Ui"), at)),
                            ],
                        },
                        named("Ui"),
                        at,
                    )
                }
                Work::Intrinsic(name, attrs, count, at) => {
                    let children = values
                        .split_off(values.len() - count)
                        .into_iter()
                        .map(|v| {
                            if jsx {
                                self.markup_call(86, vec![v], named("Html"), at)
                            } else {
                                v
                            }
                        })
                        .collect();
                    let value = self.markup_call(
                        89,
                        vec![text(name, at), attrs, list(children, named("Html"), at)],
                        named("Html"),
                        at,
                    );
                    if jsx {
                        self.markup_call(85, vec![value], named("Ui"), at)
                    } else {
                        value
                    }
                }
            };
            values.push(self.markup_temp(value, steps));
        }
        Ok(self.markup_call(
            if jsx { 84 } else { 90 },
            vec![list(values, named(if jsx { "Ui" } else { "Html" }), span)],
            named(if jsx { "Ui" } else { "Html" }),
            span,
        ))
    }
    fn markup_component(
        &mut self,
        name: &str,
        attributes: &[html::Attribute],
        range: &std::ops::Range<usize>,
        d: &ast::DeferredLiteral,
        ctx: &mut Context,
        steps: &mut Vec<(Binding, Expr)>,
    ) -> Result<(Target, Expr), Diagnostic> {
        use rava_source::diagnostic::{FactValue, Proposal, ProposalKind, Reason};
        let span = d
            .origin
            .subspan(range.start + 1..range.start + 1 + name.len())
            .unwrap();
        let source_name = component_name(name);
        let resolved = d
            .bindings
            .iter()
            .find(|(n, _, _)| n == &format!("$component:{source_name}"))
            .map_or(source_name.as_str(), |(_, r, _)| r.as_str());
        let Some(index) = self.names.get(resolved).copied() else {
            let candidates = self.names.iter().take(256).filter_map(|(n, index)| {
                let sig = self.checked_signature(*index).ok()?;
                if !self.callable_is_public(n)
                    || sig.effects != 0
                    || sig.result != named("Ui")
                    || sig.parameters.len() != 2
                    || sig.parameters[0].0 != "properties"
                    || sig.parameters[1] != ("children".into(), Ty::list(named("Ui")))
                {
                    return None;
                }
                Some(resolution_diagnostics::Candidate::component(
                    n,
                    self.callable_location(*index),
                ))
            });
            let mut error =
                self.name_problem(Reason::UnknownComponent, "E_SCOPE", name, span, candidates);
            if let Some(e) = &mut error.explanation {
                e.assistance_truncated |= self.names.len() > 256;
            }
            return Err(error);
        };
        let origin = self.callable_location(index).unwrap_or(span);
        if !self.callable_is_public(resolved) {
            return Err(document_diagnostics::component(
                self.presentation_context(),
                name,
                self.checked_signature(index)?,
                span,
                origin,
                "a public function",
                "E_PRIVATE",
            ));
        }
        let (sig, generic) = self.instantiate_signature(index, span)?;
        if sig.effects != 0 {
            return Err(document_diagnostics::component(
                self.presentation_context(),
                name,
                &sig,
                span,
                origin,
                "a pure function",
                "E_EFFECT",
            ));
        }
        if sig.parameters.len() != 2
            || sig.parameters[0].0 != "properties"
            || sig.parameters[1].0 != "children"
        {
            return Err(document_diagnostics::component(
                self.presentation_context(),
                name,
                &sig,
                span,
                origin,
                "the labels `properties:` and `children:` in that order",
                "E_TYPE",
            ));
        }
        self.solver
            .unify(&sig.result, &named("Ui"), span)
            .map_err(|e| {
                if e.code == "E_LIMIT" {
                    e
                } else {
                    document_diagnostics::component(
                        self.presentation_context(),
                        name,
                        &sig,
                        span,
                        origin,
                        "Ui as its result",
                        "E_TYPE",
                    )
                }
            })?;
        self.solver
            .unify(&sig.parameters[1].1, &Ty::list(named("Ui")), span)
            .map_err(|e| {
                if e.code == "E_LIMIT" {
                    e
                } else {
                    document_diagnostics::component(
                        self.presentation_context(),
                        name,
                        &sig,
                        span,
                        origin,
                        "List of Ui for `children:`",
                        "E_TYPE",
                    )
                }
            })?;
        let properties = sig.parameters[0].1.clone();
        let fields = self.source_construction(&properties, span).map_err(|e| {
            if e.explanation
                .as_ref()
                .is_some_and(|e| e.reason == Reason::NoFields)
            {
                document_diagnostics::component(
                    self.presentation_context(),
                    name,
                    &sig,
                    span,
                    origin,
                    "a record for `properties:`",
                    "E_TYPE",
                )
            } else {
                e
            }
        })?;
        let context = |mut error: Diagnostic| {
            if let Some(e) = &mut error.explanation {
                e.fact(
                    FactValue::Document {
                        format: "JSX".into(),
                        context: format!("properties of <{name}>"),
                    },
                    Some(span),
                );
            }
            error
        };
        let supplied: Vec<_> = attributes.iter().map(|a| a.name.clone()).collect();
        let mut seen = BTreeMap::new();
        let mut values = vec![];
        for attr in attributes {
            let at = d
                .origin
                .subspan(attr.range.start..attr.range.start + attr.name.len())
                .unwrap();
            if attr.name == "children" {
                return Err(document_diagnostics::placement(
                    "JSX",
                    "component properties",
                    "nested content for `children:`",
                    "Put child elements between the component's opening and closing tags. `children` is supplied from that content.",
                    at,
                ));
            }
            if let Some(first) = seen.insert(attr.name.clone(), at) {
                let mut error = self.field_problem(
                    Reason::DuplicateField,
                    &properties,
                    &attr.name,
                    at,
                    &fields,
                    &supplied,
                );
                error.rule = Some("R060");
                error.labels.push(rava_source::Label {
                    span: first,
                    primary: false,
                    message: format!("`{}` was first supplied here.", attr.name),
                });
                return Err(context(error));
            }
            let Some((_, ty, field_origin)) = fields.iter().find(|f| f.0 == attr.name) else {
                let mut error = self.field_problem(
                    Reason::UnknownField,
                    &properties,
                    &attr.name,
                    at,
                    &fields,
                    &supplied,
                );
                error.rule = Some("R060");
                return Err(context(error));
            };
            let value = match &attr.value {
                AttributeValue::Text(t) => text(t, d.origin.subspan(attr.range.clone()).unwrap()),
                AttributeValue::Hole(h) => self.markup_hole(h, d, ctx)?,
                AttributeValue::Url(_) => {
                    return Err(document_diagnostics::internal(
                        "JSX",
                        "R060",
                        "component URL property was prevalidated",
                        at,
                    ));
                }
            };
            self.solver.expectations.push(diagnostics::Expectation {
                ty: ty.clone(),
                reason: diagnostics::ExpectationReason::Field {
                    owner: self.display_type(&properties, at)?,
                    field: attr.name.clone(),
                },
                origin: Some(*field_origin),
            });
            let value = self.coerce(value, ty);
            self.solver.expectations.pop();
            values.push((attr.name.clone(), value.map_err(&context)?));
        }
        let missing: Vec<_> = fields.iter().filter(|f| !seen.contains_key(&f.0)).collect();
        if let Some(first) = missing.first() {
            let mut error = self.field_problem(
                Reason::MissingFields,
                &properties,
                &first.0,
                span,
                &fields,
                &supplied,
            );
            error.rule = Some("R060");
            error.message = format!(
                "`{name}` still needs {}.",
                missing
                    .iter()
                    .map(|(n, _, _)| format!("`{n}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
            .into();
            if let Some(e) = &mut error.explanation {
                let p = presentation::Presentation::prepare_iter(
                    self.presentation_context(),
                    span,
                    missing.iter().map(|field| &field.1),
                    std::iter::empty(),
                )?;
                let mut previews = p.vector(missing.len())?;
                for (field, ty, _) in &missing {
                    previews.push(p.text(format_args!("{field}=\"${{⟨{}⟩}}\"", p.ty(ty)?))?);
                }
                e.proposals.push(Proposal {
                    kind: ProposalKind::Template,
                    preferred: false,
                    needs_ownership_check: false,
                    message: "Supply each missing property with a binding of its declared type:"
                        .into(),
                    preview: p.join(previews.iter().map(String::as_str), " ", "")?,
                    preview_changes: vec![],
                    assumption: None,
                    edits: vec![],
                    evidence: vec![1],
                    validation: None,
                });
            }
            return Err(context(error));
        }
        let props = self.markup_temp(expr(Kind::Record(values), properties, span), steps);
        Ok((Target::Named(index, generic), props))
    }
    fn markdown_literal(
        &mut self,
        d: &ast::DeferredLiteral,
        ctx: &mut Context,
    ) -> Result<Expr, Diagnostic> {
        let parts = markdown::template(&d.value).map_err(|e| diagnostic(d, e))?;
        let span = d.origin.span();
        let mut chunks = vec![];
        let node = named("DataNode");
        let mut code: Option<Vec<Expr>> = None;
        for part in parts {
            match &part {
                Part::CodeStart => {
                    code = Some(vec![]);
                    continue;
                }
                Part::CodeEnd => {
                    let mut values = code.take().unwrap();
                    while values.len() > 1 {
                        let mut next = vec![];
                        let mut iter = values.into_iter();
                        while let Some(left) = iter.next() {
                            if let Some(right) = iter.next() {
                                next.push(self.internal_call(
                                    "concatenate",
                                    vec![("left".into(), left), ("right".into(), right)],
                                    Ty::String,
                                    0,
                                ));
                            } else {
                                next.push(left);
                            }
                        }
                        values = next;
                    }
                    let value = values.pop().unwrap_or_else(|| text("", span));
                    chunks.push(list(
                        vec![data_array(
                            vec![data_string(text("code", span)), data_string(value)],
                            span,
                        )],
                        node.clone(),
                        span,
                    ));
                    continue;
                }
                _ => {}
            }
            if let Some(current) = &mut code {
                let value = match part {
                    Part::Event(ref v) => text(m::string(&m::array(v).unwrap()[1]).unwrap(), span),
                    Part::Hole(ref h, _) => {
                        let v = self.markup_hole(h, d, ctx)?;
                        self.markup_text(v, d, "code", &["String", "Text"])?
                    }
                    _ => unreachable!(),
                };
                current.push(value);
                continue;
            }
            match part {
                Part::CodeStart | Part::CodeEnd => unreachable!(),
                Part::Event(v) => chunks.push(list(vec![data(&v, span)], node.clone(), span)),
                Part::Hole(h, context) => {
                    let value = self.markup_hole(&h, d, ctx)?;
                    let ty = self.solver.resolve_checked(&value.ty, value.span)?;
                    if ty == named("Markdown") {
                        if context != MdContext::Block {
                            return Err(document_diagnostics::placement(
                                "Markdown",
                                "inline or code content",
                                "a whole block for a Markdown value",
                                "Put `${binding}` on its own paragraph to include its document blocks. Insert String or Text to include inline text.",
                                value.span,
                            ));
                        }
                        chunks.push(self.markup_call(
                            94,
                            vec![value],
                            Ty::list(node.clone()),
                            span,
                        ));
                    } else {
                        let value = self.markup_text(
                            value,
                            d,
                            "text",
                            if context == MdContext::Block {
                                &["String", "Text", "Markdown"]
                            } else {
                                &["String", "Text"]
                            },
                        )?;
                        let event = data_array(
                            vec![
                                data_string(text(
                                    if context == MdContext::Code {
                                        "code"
                                    } else {
                                        "text"
                                    },
                                    span,
                                )),
                                data_string(value),
                            ],
                            span,
                        );
                        let events = if context == MdContext::Block {
                            vec![
                                data(&m::a(vec![m::s("paragraph")]), span),
                                event,
                                data(&m::a(vec![m::s("end"), m::s("paragraph")]), span),
                            ]
                        } else {
                            vec![event]
                        };
                        chunks.push(list(events, node.clone(), span));
                    }
                }
            }
        }
        let mut grouped = vec![];
        let mut static_events = vec![];
        for chunk in chunks {
            match chunk.kind {
                Kind::List(v) => static_events.extend(v),
                _ => {
                    if !static_events.is_empty() {
                        grouped.push(list(std::mem::take(&mut static_events), node.clone(), span));
                    }
                    grouped.push(chunk);
                }
            }
        }
        if !static_events.is_empty() {
            grouped.push(list(static_events, node.clone(), span));
        }
        fn join(checker: &Checker<'_>, mut chunks: Vec<Expr>, node: &Ty, span: Span) -> Expr {
            if chunks.is_empty() {
                return list(vec![], node.clone(), span);
            }
            if chunks.len() == 1 {
                return chunks.pop().unwrap();
            }
            let right = chunks.split_off(chunks.len() / 2);
            let left = join(checker, chunks, node, span);
            let right = join(checker, right, node, span);
            checker.internal_call(
                "concatenate lists",
                vec![("left".into(), left), ("right".into(), right)],
                Ty::list(node.clone()),
                0,
            )
        }
        let values = join(self, grouped, &node, span);
        Ok(self.markup_call(93, vec![values], named("Markdown"), span))
    }
}
