//! Checked structural descent keeps continuations on the admitted heap.
use super::*;
#[derive(Clone, Copy)]
pub(super) enum Node<'a> {
    Body(&'a [Statement], Span),
    Statement(&'a Statement),
    Expr(&'a Expr),
    Arm(&'a Arm),
}
impl Node<'_> {
    pub(super) fn span(self) -> Span {
        match self {
            Self::Body(_, at) => at,
            Self::Expr(e) => e.span,
            Self::Arm(a) => a.span,
            Self::Statement(s) => match s {
                Statement::Let(b, _) => b.span,
                Statement::Return(e) | Statement::Yield(e, _) | Statement::Perform(e) => e.span,
                Statement::Exit { span, .. } | Statement::ForEach { span, .. } => *span,
            },
        }
    }
}
pub(super) struct Frame<'a> {
    pub(super) node: Node<'a>,
    pub(super) depth: usize,
    pub(super) phase: u8,
    pub(super) index: usize,
    pub(super) state: Option<State>,
    pub(super) flow: Flow,
    pub(super) values: Vec<ScratchId>,
    pub(super) saved: Option<Outcome>,
    pub(super) head: Option<Outcome>,
    pub(super) inherited: bool,
}
impl<'a> Frame<'a> {
    pub(super) fn new(node: Node<'a>, state: State, depth: usize) -> Self {
        Self {
            node,
            depth,
            phase: 0,
            index: 0,
            state: Some(state),
            flow: Flow::default(),
            values: Vec::new(),
            saved: None,
            head: None,
            inherited: false,
        }
    }
}
#[allow(clippy::large_enum_variant)]
pub(super) enum Instruction<'a> {
    Complete(Flow),
    Child(Frame<'a>, Node<'a>, State, usize),
}
impl<'roots, 'a, 'm, 'originals> Transfer<'roots, 'a, 'm, 'originals> {
    pub(super) fn execute(
        &mut self,
        body: &'a [Statement],
        state: State,
        at: Span,
    ) -> Result<Flow, Diagnostic> {
        let mut frames = Vec::new();
        self.grow(&mut frames, at)?;
        frames.push(Frame::new(Node::Body(body, at), state, 0));
        let mut completed = None;
        while let Some(frame) = frames.pop() {
            let span = frame.node.span();
            self.charge(2, span)?;
            if frame.depth > 512 {
                return Err(type_diagnostics::limit(
                    "task checked IR levels",
                    512,
                    frame.depth,
                    "R058",
                    span,
                ));
            }
            let step = match frame.node {
                Node::Body(body, _) => self.body(frame, body, completed.take())?,
                Node::Statement(statement) => self.statement(frame, statement, completed.take())?,
                Node::Expr(expression) => self.expression(frame, expression, completed.take())?,
                Node::Arm(arm) => self.arm(frame, arm, completed.take())?,
            };
            match step {
                Instruction::Complete(flow) => completed = Some(flow),
                Instruction::Child(frame, node, state, depth) => {
                    if frames.len() + 2 > 3 * 512 + 1 {
                        return Err(type_diagnostics::limit(
                            "task checked IR frames",
                            3 * 512 + 1,
                            frames.len() + 2,
                            "R058",
                            span,
                        ));
                    }
                    self.grow(&mut frames, span)?;
                    frames.push(frame);
                    self.grow(&mut frames, span)?;
                    frames.push(Frame::new(node, state, depth));
                }
            }
        }
        self.drop_vector(frames);
        completed.ok_or_else(|| {
            failure(
                "The checked body must finish its transfer continuation.",
                at,
            )
        })
    }
    pub(super) fn body(
        &mut self,
        mut frame: Frame<'a>,
        body: &'a [Statement],
        child: Option<Flow>,
    ) -> Result<Instruction<'a>, Diagnostic> {
        let at = frame.node.span();
        if let Some(mut child) = child {
            let local = self.flow_local(&mut child, at)?;
            self.flow_merge(&mut frame.flow, child, at)?;
            let Some(local) = local else {
                return Ok(Instruction::Complete(frame.flow));
            };
            self.remove(local.value, at)?;
            frame.state = Some(local.state);
            frame.index += 1;
        }
        if frame.index < body.len() {
            let environment = frame
                .state
                .as_ref()
                .ok_or_else(|| failure("A body continuation needs its local state.", at))?
                .environment;
            frame.index = self.literal_bindings(environment, body, frame.index, frame.depth + 1)?;
        }
        if frame.index == body.len() {
            let state = frame
                .state
                .take()
                .ok_or_else(|| failure("A body continuation needs its local state.", at))?;
            let value = self.unit(at)?;
            self.flow_add(
                &mut frame.flow,
                Outcome {
                    exit: Exit::Local,
                    value,
                    state,
                },
                at,
            )?;
            return Ok(Instruction::Complete(frame.flow));
        }
        let state = frame
            .state
            .take()
            .ok_or_else(|| failure("A body continuation needs its local state.", at))?;
        let depth = frame.depth + 1;
        let node = Node::Statement(&body[frame.index]);
        frame.phase = 1;
        Ok(Instruction::Child(frame, node, state, depth))
    }
    pub(super) fn frame_finish(
        &mut self,
        mut frame: Frame<'a>,
        flow: Flow,
        at: Span,
    ) -> Result<Instruction<'a>, Diagnostic> {
        for id in frame.values.drain(..) {
            self.remove(id, at)?;
        }
        self.drop_vector(frame.values);
        if let Some(saved) = frame.saved.take() {
            self.drop_outcome(saved, at)?;
        }
        if let Some(head) = frame.head.take() {
            self.drop_outcome(head, at)?;
        }
        if let Some(state) = frame.state.take() {
            self.drop_state(state, at)?;
        }
        self.flow_merge(&mut frame.flow, flow, at)?;
        Ok(Instruction::Complete(frame.flow))
    }
}
