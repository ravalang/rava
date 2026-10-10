//! Borrowed visits keep type-resolution and variant work outside recursive frames.
use super::*;

#[derive(Clone, Copy)]
enum Node<'a> {
    Expression(&'a Expr),
    Statement(&'a Statement),
    Target(&'a Target, Span),
}
#[derive(Clone, Copy)]
enum Visit<'a> {
    Type(&'a Ty, Span),
    Expression(&'a Expr),
    Body(&'a [Statement]),
    Target(&'a Target, Span),
}
struct Cursor<'a> {
    node: Node<'a>,
    phase: usize,
    index: usize,
}
impl<'a> Cursor<'a> {
    fn new(node: Node<'a>) -> Self {
        Self {
            node,
            phase: usize::from(!matches!(node, Node::Expression(_))),
            index: 0,
        }
    }
    fn fixed(&mut self, visits: &[Option<Visit<'a>>]) -> Option<Visit<'a>> {
        while let Some(visit) = visits.get(self.phase - 1) {
            self.phase += 1;
            if let Some(visit) = visit {
                return Some(*visit);
            }
        }
        None
    }
}
impl<'a> Iterator for Cursor<'a> {
    type Item = Visit<'a>;

    #[inline(never)]
    fn next(&mut self) -> Option<Self::Item> {
        if let Node::Expression(value) = self.node
            && self.phase == 0
        {
            self.phase = 1;
            return Some(Visit::Type(&value.ty, value.span));
        }
        match self.node {
            Node::Expression(expression) => match &expression.kind {
                Kind::Missing(_) | Kind::Literal(_) => None,
                Kind::Binding(binding) => {
                    self.fixed(&[Some(Visit::Type(&binding.ty, binding.span))])
                }
                Kind::Construct { payload, .. } => {
                    self.fixed(&[payload.as_deref().map(Visit::Expression)])
                }
                Kind::Record(fields) => {
                    let (_, value) = fields.get(self.index)?;
                    self.index += 1;
                    Some(Visit::Expression(value))
                }
                Kind::List(values) => {
                    let value = values.get(self.index)?;
                    self.index += 1;
                    Some(Visit::Expression(value))
                }
                Kind::Project(value, ..) | Kind::Unary(_, value) | Kind::Coerce(value) => {
                    self.fixed(&[Some(Visit::Expression(value))])
                }
                Kind::Pair(left, right) | Kind::Binary(_, left, right) => self.fixed(&[
                    Some(Visit::Expression(left)),
                    Some(Visit::Expression(right)),
                ]),
                Kind::Call { target, arguments } => {
                    if self.phase == 1 {
                        self.phase = 2;
                        return Some(Visit::Target(target, expression.span));
                    }
                    let (_, value) = arguments.get(self.index)?;
                    self.index += 1;
                    Some(Visit::Expression(value))
                }
                Kind::Function { target, captures } => {
                    if self.phase == 1 {
                        self.phase = 2;
                        return Some(Visit::Target(target, expression.span));
                    }
                    let binding = captures.get(self.index)?;
                    self.index += 1;
                    Some(Visit::Type(&binding.ty, binding.span))
                }
                Kind::Conditional(condition, first, second) => self.fixed(&[
                    Some(Visit::Expression(condition)),
                    Some(Visit::Expression(first)),
                    Some(Visit::Expression(second)),
                ]),
                Kind::Match { subject, arms, .. } => {
                    if self.phase == 1 {
                        self.phase = 2;
                        return Some(Visit::Expression(subject));
                    }
                    let arm = arms.get(self.index)?;
                    if self.phase == 2 {
                        self.phase = 3;
                        if let Some(guard) = &arm.guard {
                            return Some(Visit::Expression(guard));
                        }
                    }
                    self.phase = 2;
                    self.index += 1;
                    Some(Visit::Body(&arm.body))
                }
                Kind::Pipeline {
                    initial,
                    stages,
                    subject,
                    result,
                } => {
                    if self.phase == 1 {
                        self.phase = 2;
                        return Some(Visit::Expression(initial));
                    }
                    if let Some((binding, value)) = stages.get(self.index) {
                        if self.phase == 2 {
                            self.phase = 3;
                            return Some(Visit::Type(&binding.ty, binding.span));
                        }
                        self.phase = 2;
                        self.index += 1;
                        return Some(Visit::Expression(value));
                    }
                    if self.phase == 2 {
                        self.phase = 4;
                        return Some(Visit::Type(&subject.ty, subject.span));
                    }
                    if self.phase == 4 {
                        self.phase = 5;
                        return Some(Visit::Expression(result));
                    }
                    None
                }
                Kind::Repeat {
                    state,
                    initial,
                    body,
                    ..
                } => self.fixed(&[
                    Some(Visit::Type(&state.ty, state.span)),
                    Some(Visit::Expression(initial)),
                    Some(Visit::Body(body)),
                ]),
                Kind::Propagate(value, result) => self.fixed(&[
                    Some(Visit::Expression(value)),
                    Some(Visit::Type(result, expression.span)),
                ]),
                Kind::Extract(value, index) => self.fixed(&[
                    index.as_deref().map(Visit::Expression),
                    Some(Visit::Expression(value)),
                ]),
            },
            Node::Statement(statement) => match statement {
                Statement::Let(binding, value) => self.fixed(&[
                    (value.ty != Ty::Never).then_some(Visit::Type(&binding.ty, binding.span)),
                    Some(Visit::Expression(value)),
                ]),
                Statement::Return(value)
                | Statement::Yield(value, _)
                | Statement::Perform(value) => self.fixed(&[Some(Visit::Expression(value))]),
                Statement::Exit { value, .. } => {
                    self.fixed(&[value.as_ref().map(Visit::Expression)])
                }
                Statement::ForEach {
                    item,
                    index,
                    input,
                    body,
                    ..
                } => self.fixed(&[
                    Some(Visit::Type(&item.ty, item.span)),
                    index
                        .as_ref()
                        .map(|(index, _)| Visit::Type(&index.ty, index.span)),
                    Some(Visit::Expression(input)),
                    Some(Visit::Body(body)),
                ]),
            },
            Node::Target(target, span) => match target {
                Target::Named(_, arguments) => {
                    let ty = arguments.get(self.index)?;
                    self.index += 1;
                    Some(Visit::Type(ty, span))
                }
                Target::Local(value) => self.fixed(&[Some(Visit::Expression(value))]),
                Target::Primitive(_, signature)
                | Target::Standard(_, signature)
                | Target::Adapter(_, signature) => {
                    if let Some((_, ty)) = signature.parameters.get(self.index) {
                        self.index += 1;
                        return Some(Visit::Type(ty, span));
                    }
                    if self.phase == 1 {
                        self.phase = 2;
                        Some(Visit::Type(&signature.result, span))
                    } else {
                        None
                    }
                }
            },
        }
    }
}
impl Checker<'_> {
    pub(in crate::elaboration) fn check_determined_stmts(
        &self,
        body: &[Statement],
    ) -> Result<(), Diagnostic> {
        for statement in body {
            self.visit_determined(Node::Statement(statement))?;
        }
        Ok(())
    }

    fn visit_determined(&self, node: Node<'_>) -> Result<(), Diagnostic> {
        for visit in Cursor::new(node) {
            match visit {
                Visit::Type(ty, span) => self.determine_node_type(ty, span)?,
                Visit::Expression(value) => self.visit_determined(Node::Expression(value))?,
                Visit::Body(body) => self.check_determined_stmts(body)?,
                Visit::Target(target, span) => self.visit_determined(Node::Target(target, span))?,
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn determine_node_type(&self, ty: &Ty, span: Span) -> Result<(), Diagnostic> {
        self.solver.determined(ty, span)
    }
}
